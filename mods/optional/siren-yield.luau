-- Make Way v1.0 (siren-yield.luau): traffic makes way for the player's emergency vehicle.
-- Install: copy this file into the VODKA folder's scripts\ folder. See Make-Way-README.md.
--
-- While the player drives a vehicle with its siren on, NPC drivers ahead of it in
-- the same direction steer to their side of the road for a moment, so the player
-- can pass. Oncoming drivers move to their own right and slow right down; cross
-- traffic about to cut across the player's path brakes to a stop (TASK_VEHICLE_TEMP_ACTION 27) until
-- the player is through. Created 16-12-2026.
--
-- Finding traffic (VISE docs, entity-lifecycle-1.0.2.1.md, section 5):
--   PED::GET_PED_NEARBY_VEHICLES (ped, &out) writes a pointer to a new script array
--   into out[0]: u32 count at +0x08, u32 element size 0x10 at +0x10, 16-byte vehicle
--   handles from +0x28 (capacity 32, about 50-66 m around the player). The array is
--   freed at the next wait, so it is copied in the same tick with vise.memory.read,
--   which returns nil instead of faulting on a bad address.
--   GET_CLOSEST_VEHICLE is not used: with model 0 it made the game fault.
--
-- VEHICLE::GET_PED_IN_VEHICLE_SEAT is called by hash (0x8F49AC9944BF22DD): the
-- installed native map gives that name to GET_LAST_PED_IN_VEHICLE_SEAT.
--
-- Crash guard: before an untested native is called for the first time, its name is
-- saved; once it returned, it is marked as working. If the game crashed during that
-- first call, the next load finds the name still pending and never calls it again.
--
-- Ctrl + J turns the helper on / off (kept across restarts). A small line on the HUD
-- shows how many drivers it is moving while the siren is on.

local CONFIG = {
    scan_interval_s = 0.3, -- how often nearby traffic is checked
    -- How far ahead drivers react: the distance the player covers in range_time_s, kept
    -- between range_min_m and range_max_m (the game's nearby list reaches about 50-66 m).
    range_time_s = 4.0,
    range_min_m = 30.0,
    range_max_m = 66.0,
    range_behind_m = 6.0, -- a car alongside / just behind still moves over
    lane_half_width_m = 9.0, -- how far to the side of the player's line a car still reacts
    same_direction_dot = 0.3, -- only cars heading roughly the player's way
    min_player_speed_mps = 2.0, -- standing still: nobody is pushed aside
    -- Making way: the driver gets a target point ahead of it, shifted to its side, and
    -- drives there itself (TASK_VEHICLE_DRIVE_STRAIGHT_TO_POINT steers smoothly toward it,
    -- unlike TASK_VEHICLE_TEMP_ACTION's full-lock turns). Afterwards it is sent back to
    -- normal traffic with TASK_VEHICLE_DRIVE_WANDER and the game's default driving flags.
    side_shift_m = 2.5, -- how far toward its side the target point lies
    always_right = false, -- true: everyone moves right; false: away from the player's line
    in_front_m = 1.5, -- a car this close to the player's line counts as right in front: it moves right
    side_keep_s = 15.0, -- a car keeps the side it was given first for this long
    look_ahead_s = 1.6, -- target distance = speed * look_ahead_s ...
    look_ahead_min_m = 15.0, -- ... but at least this
    look_ahead_max_m = 30.0, -- ... and at most this
    slow_factor = 0.6, -- speed while making way, relative to its own speed
    slow_min_mps = 6.0, -- also what a standing car moves over with
    passed_m = 8.0, -- back to normal driving once the player is this far ahead of the car ...
    make_way_max_s = 10.0, -- ... or after this long at the latest
    cooldown_s = 3.5, -- a driver is not given a new manoeuvre before this
    wander_flags = 0x104083, -- the game's default TASK_VEHICLE_DRIVE_WANDER flags (VISE docs)
    wander_min_mps = 10.0,
    -- Oncoming traffic (heading against the player): moves to its own right, away from the player.
    oncoming = true,
    oncoming_dot = -0.3, -- heading below this (relative to the player's) counts as oncoming
    oncoming_slow_factor = 0.3, -- slows right down while making way
    oncoming_min_mps = 3.0,
    -- Cross traffic (heading toward the player's line, also at an angle): stops before the player's path.
    cross_stop = true,
    cross_min_lat = 0.5, -- share of its heading toward the player's line (0.5 = at least 30 degrees)
    cross_side_max_m = 40.0, -- how far to the side of the player's line a crossing car still stops
    cross_clear_m = 4.0, -- closer than this it is already in the junction: it drives on
    cross_stop_max_s = 8, -- longest stop (whole seconds), ended earlier once the player is through
    cross_passed_m = 3.0, -- the car drives on once the player is this far past it
    -- true: write a status line per scan and a speed check per stopped crossing car to vise.log.
    -- Off by default: only "loaded" and the crash guard's messages are logged.
    debug_log = false,
}

local SEAT_NATIVE = "0x8F49AC9944BF22DD" -- VEHICLE::GET_PED_IN_VEHICLE_SEAT (h,i32->h)
local DRIVER_SEAT = -1
local ARRAY_MAX = 32

local enabled = vise.storage.get("enabled")
if enabled == nil then
    enabled = true
end

-- Crash guard -----------------------------------------------------------------

-- Stopping cross traffic: TASK_VEHICLE_TEMP_ACTION(ped, veh, 27, ms) brakes the car to a stop
-- for ms (VISE docs, vehicles-driving-traffic, tested). VEHICLE::BRING_VEHICLE_TO_HALT returned
-- fine on 16-12-2026 but the traffic AI drove on regardless, so it is not used.
local BRAKE_NATIVE = "TASK::TASK_VEHICLE_TEMP_ACTION"
local BRAKE_TO_STOP = 27
-- Vehicles and drivers that belong to a mission are left alone: re-tasking them broke a story
-- mission (reported 17-12-2026). VISE docs: leave other scripts' mission entities alone.
local MISSION_NATIVE = "ENTITY::IS_ENTITY_A_MISSION_ENTITY" -- h->b

local GUARDED = {
    SEAT_NATIVE,
    "TASK::TASK_VEHICLE_DRIVE_STRAIGHT_TO_POINT",
    "TASK::TASK_VEHICLE_DRIVE_WANDER",
    BRAKE_NATIVE,
    MISSION_NATIVE,
}
local guard_state: { [string]: string } = {}
for _, name in ipairs(GUARDED) do
    local key = "guard2:" .. name
    local s = vise.storage.get(key)
    if s == "pending" then
        s = "broken"
        vise.storage.set(key, s)
        vise.log("siren-yield: " .. name .. " crashed the game last time; it stays off")
    end
    guard_state[name] = if type(s) == "string" then s else "untested"
end

local function call(name: string, sig: string, ...): (boolean, ...any)
    return pcall(vise.native.call, name, sig, ...)
end

-- Calls a guarded native. Returns false without calling it once it is known broken.
local function guarded(name: string, sig: string, ...): (boolean, ...any)
    local state = guard_state[name]
    if state == "broken" then
        return false
    end
    if state ~= "ok" then
        vise.storage.set("guard2:" .. name, "pending")
        vise.log("siren-yield: first call of " .. name)
    end
    local results = table.pack(call(name, sig, ...))
    if state ~= "ok" then
        local now = if results[1] then "ok" else "broken"
        guard_state[name] = now
        vise.storage.set("guard2:" .. name, now)
        vise.log(string.format("siren-yield: %s -> %s (%s)", name, now, tostring(results[2])))
    end
    return table.unpack(results, 1, results.n)
end

-- State -----------------------------------------------------------------------

local status = { siren = false, found = 0, moved = 0, halted = 0, note = "" }
local stats = { cand = 0, seat_m1 = 0, seat_0 = 0, none = 0, mission = 0 }

-- True when the entity belongs to a mission (or the check itself is unavailable: then play safe).
local function is_mission(h: string): boolean
    local ok, m = guarded(MISSION_NATIVE, "h->b", h)
    if not ok then
        return true
    end
    return m == true
end
local scan_timer = 0.0
local last_moved: { [string]: number } = {}
-- The side each car was sent to (1 right, -1 left) and when: kept so it does not flip.
local given_side: { [string]: { dir: number, at: number } } = {}
-- Drivers making way, sent back to normal traffic at `at`: { [veh] = {driver, at, speed, halt} }.
-- halt = true: a crossing car braking to a stop; it drives on once the player is cross_passed_m past it.
-- t0 / checked: when a crossing car was told to stop, and whether its speed 1.5 s later was logged.
local resume: {
    [string]: { driver: string, at: number, speed: number, halt: boolean, t0: number, checked: boolean },
} = {}
local clock = 0.0
local banner_text: string? = nil
local banner_until = 0.0
local last_diag = ""

local function valid(h: any): boolean
    return type(h) == "string" and vise.native.handle_valid(h)
end

-- Per-scan diagnostics, only with CONFIG.debug_log on.
local function diag(text: string)
    if CONFIG.debug_log and text ~= last_diag then
        last_diag = text
        vise.log("siren-yield: " .. text)
    end
end

local function show_banner(text: string, seconds: number)
    banner_text = text
    banner_until = clock + seconds
end

-- Traffic ---------------------------------------------------------------------

-- Vehicles around the player, copied out of the game's script array this tick.
local function nearby_vehicles(ped: string): { string }
    local out = buffer.create(16)
    local ok = call("PED::GET_PED_NEARBY_VEHICLES", "h,buf->", ped, out)
    if not ok then
        status.note = "nearby call failed"
        return {}
    end
    local lo, hi = buffer.readu32(out, 0), buffer.readu32(out, 4)
    local at = lo + hi * 4294967296
    if at == 0 then
        status.note = "no array"
        return {}
    end
    local head = vise.memory.read(at, 0x28)
    if head == nil then
        status.note = "array not readable"
        return {}
    end
    local count = buffer.readu32(head, 0x08)
    local size = buffer.readu32(head, 0x10)
    if size ~= 0x10 or count > 0xFFFF then
        status.note = string.format("odd array (count %d, size %d)", count, size)
        return {}
    end
    count = math.min(count, ARRAY_MAX)
    if count == 0 then
        status.note = ""
        return {}
    end
    local items = vise.memory.read(at + 0x28, count * 0x10)
    if items == nil then
        status.note = "items not readable"
        return {}
    end
    status.note = ""
    local list = {}
    for i = 0, count - 1 do
        local h = buffer.readstring(items, i * 0x10, 0x10)
        if valid(h) then
            table.insert(list, h)
        end
    end
    return list
end

-- Drivers the player has passed (or that waited long enough) drive on normally.
-- Without a player position (siren off, out of the car) all of them drive on.
local function resume_drivers(px: number?, py: number?, fx: number?, fy: number?)
    for veh, r in pairs(resume) do
        local passed = px == nil
        if px ~= nil then
            local ok_rc, rx, ry = call("ENTITY::GET_ENTITY_COORDS", "h,b->v3", veh, true)
            if ok_rc and type(rx) == "number" then
                local margin = if r.halt then CONFIG.cross_passed_m else CONFIG.passed_m
                passed = (rx - px) * fx + (ry - py) * fy < -margin
            end
        end
        if passed or clock >= r.at or not valid(veh) then
            if valid(veh) and valid(r.driver) then
                guarded(
                    "TASK::TASK_VEHICLE_DRIVE_WANDER",
                    "h,h,f32,u32,b->",
                    r.driver,
                    veh,
                    math.max(r.speed, CONFIG.wander_min_mps),
                    CONFIG.wander_flags,
                    false
                )
            end
            resume[veh] = nil
        else
            last_moved[veh] = clock -- still making way: no new manoeuvre meanwhile
            if r.halt and not r.checked and clock - r.t0 >= 1.5 then
                -- Check: did the stop order actually slow the car down?
                r.checked = true
                local ok_s2, s2 = call("ENTITY::GET_ENTITY_SPEED", "h->f32", veh)
                if CONFIG.debug_log and ok_s2 and type(s2) == "number" then
                    vise.log(string.format("siren-yield: cross stop check: %.1f m/s at the order, %.1f m/s 1.5 s later", r.speed, s2))
                end
            end
        end
    end
end

local range_ahead_m = 30.0

local function make_way(player: string, player_veh: string, px: number, py: number, fx: number, fy: number)
    resume_drivers(px, py, fx, fy)
    local list = nearby_vehicles(player)
    status.found = #list
    local moved, halted = 0, 0
    for _, veh in ipairs(list) do
        if veh ~= player_veh and (last_moved[veh] == nil or clock - last_moved[veh] >= CONFIG.cooldown_s) then
            local ok_c, vx, vy, vz = call("ENTITY::GET_ENTITY_COORDS", "h,b->v3", veh, true)
            local ok_f, ox, oy = call("ENTITY::GET_ENTITY_FORWARD_VECTOR", "h->v3", veh)
            if ok_c and ok_f and type(vx) == "number" and type(ox) == "number" then
                local dx, dy = vx - px, vy - py
                local ahead = dx * fx + dy * fy -- distance along the player's heading
                local side = dx * fy - dy * fx -- > 0: right of the player's line
                local dot = ox * fx + oy * fy -- 1 same heading, -1 oncoming, 0 crossing
                local lat = ox * fy - oy * fx -- the car's heading toward the player's right
                -- "same", "oncoming" or "cross"; nil: not in the way.
                local kind: string? = nil
                if ahead <= range_ahead_m and ahead >= -CONFIG.range_behind_m and math.abs(side) <= CONFIG.lane_half_width_m then
                    if dot >= CONFIG.same_direction_dot then
                        kind = "same"
                    elseif CONFIG.oncoming and dot <= CONFIG.oncoming_dot and ahead >= 0.0 then
                        kind = "oncoming"
                    end
                end
                if
                    kind == nil
                    and CONFIG.cross_stop
                    and math.abs(lat) >= CONFIG.cross_min_lat
                    and ahead >= 0.0
                    and ahead <= range_ahead_m
                    and math.abs(side) >= CONFIG.cross_clear_m
                    and math.abs(side) <= CONFIG.cross_side_max_m
                    and side * lat < 0.0 -- heading toward the player's line, not away from it
                then
                    kind = "cross"
                end
                if kind ~= nil and is_mission(veh) then
                    stats.mission += 1
                    kind = nil
                end
                if kind ~= nil then
                    stats.cand += 1
                    local ok_d, driver = guarded(SEAT_NATIVE, "h,i32->h", veh, DRIVER_SEAT)
                    if ok_d and valid(driver) then
                        stats.seat_m1 += 1
                    else
                        -- Seat numbering may start at 0 for the driver in this build.
                        ok_d, driver = guarded(SEAT_NATIVE, "h,i32->h", veh, 0)
                        if ok_d and valid(driver) then
                            stats.seat_0 += 1
                        else
                            stats.none += 1
                        end
                    end
                    if ok_d and valid(driver) and driver ~= player and is_mission(driver) then
                        stats.mission += 1
                        ok_d = false
                    end
                    if ok_d and valid(driver) and driver ~= player then
                        local ok_sp, vspeed = call("ENTITY::GET_ENTITY_SPEED", "h->f32", veh)
                        local speed = if ok_sp and type(vspeed) == "number" then vspeed else 8.0
                        if kind == "cross" then
                            -- Brake to a stop and stay there; sent back to normal driving once the
                            -- player is through (or after cross_stop_max_s).
                            local ok_h = guarded(
                                BRAKE_NATIVE,
                                "h,h,i32,i32->",
                                driver,
                                veh,
                                BRAKE_TO_STOP,
                                CONFIG.cross_stop_max_s * 1000
                            )
                            if ok_h then
                                last_moved[veh] = clock
                                resume[veh] = {
                                    driver = driver,
                                    at = clock + CONFIG.cross_stop_max_s,
                                    speed = speed,
                                    halt = true,
                                    t0 = clock,
                                    checked = false,
                                }
                                halted += 1
                            end
                        else
                            -- Same direction: away from the player's line (right when right in front).
                            -- Oncoming: always to its own right, which is away from the player.
                            local dir
                            local g = given_side[veh]
                            if g ~= nil and clock - g.at < CONFIG.side_keep_s then
                                dir = g.dir
                            elseif kind == "oncoming" then
                                dir = 1
                            else
                                dir = if CONFIG.always_right or side > -CONFIG.in_front_m then 1 else -1
                            end
                            given_side[veh] = { dir = dir, at = clock }
                            local factor = if kind == "oncoming" then CONFIG.oncoming_slow_factor else CONFIG.slow_factor
                            local min_mps = if kind == "oncoming" then CONFIG.oncoming_min_mps else CONFIG.slow_min_mps
                            local olen = math.sqrt(ox * ox + oy * oy)
                            local ux, uy = ox / olen, oy / olen -- the car's own heading
                            local ahead_m =
                                math.clamp(speed * CONFIG.look_ahead_s, CONFIG.look_ahead_min_m, CONFIG.look_ahead_max_m)
                            -- Right of the car's heading is (uy, -ux).
                            local tx = vx + ux * ahead_m + uy * CONFIG.side_shift_m * dir
                            local ty = vy + uy * ahead_m - ux * CONFIG.side_shift_m * dir
                            local ok_t = guarded(
                                "TASK::TASK_VEHICLE_DRIVE_STRAIGHT_TO_POINT",
                                "h,h,v3,f32,f32,u32,b->",
                                driver,
                                veh,
                                tx,
                                ty,
                                vz or 0.0,
                                math.max(speed * factor, min_mps),
                                2.0,
                                0,
                                false
                            )
                            if ok_t then
                                last_moved[veh] = clock
                                resume[veh] = {
                                    driver = driver,
                                    at = clock + CONFIG.make_way_max_s,
                                    speed = speed,
                                    halt = false,
                                    t0 = clock,
                                    checked = true,
                                }
                                moved += 1
                            end
                        end
                    end
                end
            end
        end
    end
    -- The HUD shows how many drivers are making way / stopped right now, not just this scan's new ones.
    status.moved, status.halted = 0, 0
    for _, r in pairs(resume) do
        if r.halt then
            status.halted += 1
        else
            status.moved += 1
        end
    end
    diag(string.format(
        "siren on: %d vehicles near, new %d moved, %d stopped, now %d / %d %s | totals: in range %d, driver seat -1 %d, seat 0 %d, none %d, mission %d",
        status.found, moved, halted, status.moved, status.halted, status.note,
        stats.cand, stats.seat_m1, stats.seat_0, stats.none, stats.mission
    ))
end

-- Loop ------------------------------------------------------------------------

vise.on_tick(function(dt: number)
    local safe_dt = math.clamp(dt, 0.0, 0.25)
    clock += safe_dt

    if vise.input.is_down("CTRL") and vise.input.just_pressed("J") then
        enabled = not enabled
        vise.storage.set("enabled", enabled)
        show_banner(if enabled then "Make Way ON" else "Make Way OFF", 2.0)
    end

    if not enabled or not vise.native.available() then
        status.siren = false
        return
    end

    scan_timer -= safe_dt
    if scan_timer > 0.0 then
        return
    end
    scan_timer = CONFIG.scan_interval_s

    local ok_ped, ped = call("PLAYER::PLAYER_PED_ID", "->h")
    if not ok_ped or not valid(ped) then
        return
    end
    local ok_v, veh = call("PED::GET_VEHICLE_PED_IS_USING", "h,b->h", ped, false)
    if not ok_v or not valid(veh) then
        status.siren = false
        resume_drivers()
        return
    end
    local ok_s, siren = call("VEHICLE::IS_VEHICLE_SIREN_ON", "h->b", veh)
    if not ok_s or siren ~= true then
        status.siren = false
        resume_drivers()
        return
    end
    status.siren = true

    local ok_spd, speed = call("ENTITY::GET_ENTITY_SPEED", "h->f32", veh)
    if not ok_spd or type(speed) ~= "number" or speed < CONFIG.min_player_speed_mps then
        status.found, status.moved, status.halted = 0, 0, 0
        local ok_pc, sx, sy = call("ENTITY::GET_ENTITY_COORDS", "h,b->v3", veh, true)
        local ok_pf, sfx, sfy = call("ENTITY::GET_ENTITY_FORWARD_VECTOR", "h->v3", veh)
        if ok_pc and ok_pf and type(sx) == "number" and type(sfx) == "number" then
            resume_drivers(sx, sy, sfx, sfy)
        end
        return
    end
    local ok_c, px, py = call("ENTITY::GET_ENTITY_COORDS", "h,b->v3", veh, true)
    local ok_f, fx, fy = call("ENTITY::GET_ENTITY_FORWARD_VECTOR", "h->v3", veh)
    if not ok_c or not ok_f or type(px) ~= "number" or type(fx) ~= "number" then
        return
    end
    local len = math.sqrt(fx * fx + fy * fy)
    if len < 0.01 then
        return
    end
    range_ahead_m = math.clamp(speed * CONFIG.range_time_s, CONFIG.range_min_m, CONFIG.range_max_m)
    make_way(ped, veh, px, py, fx / len, fy / len)

    for h, t in pairs(last_moved) do
        if clock - t > 30.0 then
            last_moved[h] = nil
        end
    end
    for h, g in pairs(given_side) do
        if clock - g.at > 30.0 then
            given_side[h] = nil
        end
    end
end)

vise.ui.on_hud(function()
    if banner_text ~= nil and clock < banner_until then
        vise.ui.draw_rect(24, 120, 260, 30, 0.05, 0.07, 0.14, 0.85, 6.0)
        vise.ui.draw_text(36, 127, banner_text, 0.95, 0.95, 1.0, 1.0)
    end
    if enabled and status.siren then
        vise.ui.draw_text(
            24,
            156,
            string.format(
                "Siren: %d vehicles near, %d making way, %d stopped",
                status.found,
                status.moved,
                status.halted
            ),
            0.55,
            0.75,
            1.0,
            0.9
        )
    end
end)

vise.log("siren-yield: loaded (Ctrl + J toggles)")
