-- Chaos Mod for GTA VI 1.0.2.1 under VISE. 37 effects.
-- F6 toggles chaos. Open the VISE menu (F4) to change the solo interval and duration.
-- Synced mode chooses a weighted effect every 30 real-time seconds using the POSIX
-- clock. Everyone needs the same script and synchronized PC clocks. Driving effects
-- can be missed if the local player is outside the driver's seat.

local KEY_TOGGLE = "F6"

local enabled = vise.storage.get("enabled") ~= false
local interval = math.clamp(tonumber(vise.storage.get("interval")) or 30, 10, 120) -- seconds between effects
local duration = math.clamp(tonumber(vise.storage.get("duration")) or 20, 5, 60) -- seconds a timed effect lasts
local synced = vise.storage.get("synced") == true
local SYNC_INTERVAL, SYNC_DURATION = 30, 20 -- fixed, so every player's game agrees
local last_slot: number? = nil
local sync_failed = false

local until_next = interval
local last_effect: string? = nil
local restore_requested = false
local waiting = false
local banner, banner_left = "", 0.0

local function call(name: string, sig: string, ...: any): (boolean, ...any)
    return pcall(vise.native.call, name, sig, ...)
end

-- nil means the existence query failed and cleanup can retry.
local function entity_exists(handle: any): boolean?
    if not vise.native.handle_valid(handle) then
        return false
    end
    local ok, exists = call("ENTITY::DOES_ENTITY_EXIST", "h->b", handle)
    if ok then
        return exists
    end
    return nil
end

local function player(): any?
    local ok, ped = call("PLAYER::PLAYER_PED_ID", "->h")
    if ok and entity_exists(ped) then
        local checked, dead = call("ENTITY::IS_ENTITY_DEAD", "h->b", ped)
        if checked and not dead then
            return ped
        end
    end
    return nil
end

local function vehicle(ped: any): any?
    local ok, veh = call("PED::GET_VEHICLE_PED_IS_USING", "h,b->h", ped, false)
    if ok and entity_exists(veh) then
        local checked, driver = call("VEHICLE::GET_PED_IN_VEHICLE_SEAT", "h,i32->h", veh, -1)
        if checked and driver == ped then
            return veh
        end
    end
    return nil
end

local function coords(ent: any): (number?, number?, number?)
    local ok, x, y, z = call("ENTITY::GET_ENTITY_COORDS", "h,b->v3", ent, true)
    if ok then
        return x, y, z
    end
    return nil, nil, nil
end

local function weather(key: string)
    local h = vise.joaat(key)
    return call("MISC::SET_CURR_WEATHER_STATE", "u32,u32,f32,b->", h, h, 0.0, true)
end

local function natural_weather()
    local clear = call("MISC::CLEAR_OVERRIDE_WEATHER", "->")
    local persist = call("MISC::CLEAR_WEATHER_TYPE_PERSIST", "->")
    local thaw = call("MISC::_SET_WEATHER_TYPE_FROZEN", "b->", false)
    return clear and persist and thaw
end

local function wanted(level: number)
    return function(ped, _, st)
        local ok, previous = call("PLAYER::GET_PLAYER_WANTED_LEVEL", "h->i32", ped)
        if not ok then
            return false
        end
        st.wanted = previous
        if level == 0 then
            return call("PLAYER::CLEAR_PLAYER_WANTED_LEVEL", "h->", ped)
        end
        return call("PLAYER::SET_PLAYER_WANTED_LEVEL", "h,i32->", ped, level)
    end
end

local function restore_wanted(ped, _, st)
    if st.wanted == nil then
        return true
    end
    if st.wanted == 0 then
        return call("PLAYER::CLEAR_PLAYER_WANTED_LEVEL", "h->", ped)
    end
    return call("PLAYER::SET_PLAYER_WANTED_LEVEL", "h,i32->", ped, st.wanted)
end

local function save_clock(_, _, st)
    local ok_h, h = call("CLOCK::GET_CLOCK_HOURS", "->i32")
    local ok_m, m = call("CLOCK::GET_CLOCK_MINUTES", "->i32")
    local ok_s, sec = call("CLOCK::GET_CLOCK_SECONDS", "->i32")
    if not (ok_h and ok_m and ok_s) then
        return false
    end
    st.clock = h * 3600 + m * 60 + sec
    return true
end

local function set_clock(seconds: number)
    local t = math.floor(seconds) % 86400
    return call("CLOCK::SET_CLOCK_TIME", "i32,i32,i32,b->", t // 3600, t // 60 % 60, t % 60, false)
end

local function restore_clock(_, _, st)
    return st.clock == nil or set_clock(st.clock)
end

local function fixed_clock(hour: number)
    return function(ped, veh, st)
        return save_clock(ped, veh, st) and set_clock(hour * 3600)
    end
end

local function time_scale(scale: number)
    return function(_, _, st)
        local ok, previous = call("MISC::_GET_SCRIPT_TIME_SCALE", "->f32")
        if not ok then
            return false
        end
        st.scale = previous
        return call("MISC::SET_TIME_SCALE", "f32->", scale)
    end
end

local function restore_time_scale(_, _, st)
    return st.scale == nil or call("MISC::SET_TIME_SCALE", "f32->", st.scale)
end

local function on_foot(ped: any): boolean
    local ok, result = call("PED::IS_PED_ON_FOOT", "h->b", ped)
    return ok and result
end

local function pulse(st, elapsed: number, seconds: number): boolean
    if elapsed < (st.next_pulse or 0) then
        return false
    end
    st.next_pulse = elapsed + seconds
    return true
end

local function boom_near(ped: any, dist: number, scale: number)
    local x, y, z = coords(ped)
    if not x then
        return
    end
    local a = math.random() * math.pi * 2
    call("FIRE::ADD_EXPLOSION", "v3,i32,f32,b,b,f32->", x + math.cos(a) * dist, y + math.sin(a) * dist, z, 0, scale, true, false, 0.5)
end

-- A spawn rule while the effect runs (VISE swaps the model of every ped or vehicle the game spawns).
local function swap_spawns(kind: string, pool: { string }, chance: number)
    return function(_, _, st)
        if vise.spawn.available() then
            local hashes = {}
            for _, name in pool do
                table.insert(hashes, vise.mm3_64(name)) -- GTA VI model keys are 64-bit MurmurHash3 of the name
            end
            local token = vise.spawn.add_rule({ kind = kind, action = "replace", replace_with = hashes, chance = chance })
            if type(token) == "number" then
                st.token = token
                return true
            end
        end
        return false
    end
end

local function unswap(_, _, st)
    if st.token then
        vise.spawn.remove(st.token)
    end
end

local function crowd()
    call("PED::SET_PED_DENSITY_MULTIPLIER_THIS_FRAME", "f32->", 2.0)
end

-- Stop handlers receive the original targets. Entity-only cleanup requires that
-- target to still exist. World cleanup runs even when the player is unavailable.
type Effect = {
    name: string,
    timed: boolean?,
    needs_vehicle: boolean?,
    needs_on_foot: boolean?,
    target: string?,
    weight: number?,
    limit: number?,
    start: ((any, any?, any) -> any)?,
    tick: ((any, any?, any, number) -> any)?,
    stop: ((any, any?, any) -> any)?,
}

local EFFECTS: { Effect } = {
    { name = "Wanted: 3 stars", timed = true, target = "ped", weight = 2, start = wanted(3), stop = restore_wanted },
    { name = "Wanted: 5 stars", timed = true, target = "ped", weight = 1, limit = 10, start = wanted(5), stop = restore_wanted },
    { name = "Heat off", timed = true, target = "ped", start = wanted(0), stop = restore_wanted },
    {
        name = "Cops look away",
        target = "ped",
        timed = true,
        start = function(ped) return call("PLAYER::SET_POLICE_IGNORE_PLAYER", "h,b->", ped, true) end,
        stop = function(ped) return call("PLAYER::SET_POLICE_IGNORE_PLAYER", "h,b->", ped, false) end,
    },
    { name = "Close call", weight = 1, start = function(ped) boom_near(ped, 12.0, 0.8) end },
    {
        name = "Fireworks", weight = 1,
        timed = true,
        tick = function(ped, _, st, elapsed)
            if pulse(st, elapsed, 2.0) then
                boom_near(ped, 18.0 + math.random() * 12.0, 0.6)
            end
        end,
    },
    {
        name = "Lightning storm", weight = 1,
        timed = true,
        start = function() return weather("thunder") end,
        tick = function(ped, _, st, elapsed)
            if pulse(st, elapsed, 4.0) then
                local x, y, z = coords(ped)
                if x then
                    local a = math.random() * math.pi * 2
                    call("MISC::_FORCE_LIGHTNING_STRIKE_AT_COORDS", "v3->", x + math.cos(a) * 25.0, y + math.sin(a) * 25.0, z)
                    call("MISC::FORCE_LIGHTNING_FLASH", "->")
                end
            end
        end,
        stop = natural_weather,
    },
    {
        name = "Hurricane", weight = 1,
        timed = true,
        start = function()
            return weather("hurricane")
        end,
        stop = natural_weather,
    },
    { name = "Sunny day", timed = true, start = function() return weather("sunny") end, stop = natural_weather },
    { name = "Midnight", timed = true, start = fixed_clock(0), stop = restore_clock },
    { name = "High noon", timed = true, start = fixed_clock(12), stop = restore_clock },
    {
        name = "Gale force",
        timed = true,
        weight = 2,
        start = function() return call("MISC::SET_WIND_SPEED", "f32->", 18.0) end,
        stop = function() return call("MISC::SET_WIND_SPEED", "f32->", -1.0) end,
    },
    {
        name = "Fast forward",
        timed = true,
        weight = 2,
        start = time_scale(1.35),
        stop = restore_time_scale,
    },
    {
        name = "Slow motion",
        timed = true,
        start = time_scale(0.4),
        stop = restore_time_scale,
    },
    {
        name = "Moon gravity", weight = 1, limit = 8,
        needs_on_foot = true,
        target = "ped",
        timed = true,
        start = function(ped) return call("ENTITY::SET_ENTITY_HAS_GRAVITY", "h,b->", ped, false) end,
        stop = function(ped) return call("ENTITY::SET_ENTITY_HAS_GRAVITY", "h,b->", ped, true) end,
    },
    { name = "Yeet", weight = 1, start = function(ped) return call("ENTITY::SET_ENTITY_VELOCITY", "h,v3->", ped, 0.0, 0.0, 22.0) end },
    {
        name = "Invincible",
        target = "ped",
        timed = true,
        start = function(ped, _, st)
            local ok, damageable = call("ENTITY::GET_ENTITY_CAN_BE_DAMAGED", "h->b", ped)
            if not ok then
                return false
            end
            st.damageable = damageable
            return call("ENTITY::SET_ENTITY_CAN_BE_DAMAGED", "h,b->", ped, false)
        end,
        stop = function(ped, _, st)
            return st.damageable == nil or call("ENTITY::SET_ENTITY_CAN_BE_DAMAGED", "h,b->", ped, st.damageable)
        end,
    },
    {
        name = "Infinite ammo",
        target = "ped",
        timed = true,
        start = function(ped) return call("WEAPON::_SET_PED_INFINITE_AMMO_CLIP", "h,b->", ped, true) end,
        stop = function(ped) return call("WEAPON::_SET_PED_INFINITE_AMMO_CLIP", "h,b->", ped, false) end,
    },
    {
        name = "Ghost",
        target = "ped",
        timed = true,
        start = function(ped, _, st)
            local ok, alpha = call("ENTITY::GET_ENTITY_ALPHA", "h->i32", ped)
            if not ok then
                return false
            end
            st.alpha = alpha
            return call("ENTITY::SET_ENTITY_ALPHA", "h,i32,b->", ped, 70, false)
        end,
        stop = function(ped, _, st)
            return st.alpha == nil or call("ENTITY::SET_ENTITY_ALPHA", "h,i32,b->", ped, st.alpha, false)
        end,
    },
    {
        name = "Sonic legs",
        target = "ped",
        timed = true,
        tick = function(ped) return call("PED::SET_PED_MOVE_RATE_OVERRIDE", "h,f32->", ped, 1.45) end,
        stop = function(ped) return call("PED::SET_PED_MOVE_RATE_OVERRIDE", "h,f32->", ped, 1.0) end,
    },
    {
        name = "Sidewalk rush",
        timed = true,
        tick = function()
            call("PED::SET_PED_DENSITY_MULTIPLIER_THIS_FRAME", "f32->", 3.0)
        end,
    },
    {
        name = "Ghost town",
        timed = true,
        tick = function()
            call("VEHICLE::SET_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME", "f32->", 0.0)
            call("PED::SET_PED_DENSITY_MULTIPLIER_THIS_FRAME", "f32->", 0.0)
        end,
    },
    -- The world around you.
    {
        name = "Tornado", weight = 1, limit = 8,
        timed = true,
        start = function(ped, _, st)
            local x, y, z = coords(ped)
            local ok_f, fx, fy = call("ENTITY::GET_ENTITY_FORWARD_VECTOR", "h->v3", ped)
            if x and ok_f then
                local ok, id = call("PED::CREATE_GRAVITY_WELL", "i32,h,f32,f32,f32,f32,f32,f32,b->i32", 0, ped, x + fx * 25.0, y + fy * 25.0, z, 40.0, 65.0, st.length, true)
                if ok and id >= 0 then
                    st.well = id
                    return true
                end
            end
            return false
        end,
        stop = function(_, _, st)
            if st.well then
                return call("PED::_DELETE_GRAVITY_WELL", "i32,i32->", 0, st.well)
            end
        end,
    },
    {
        name = "Mass panic",
        timed = true,
        tick = function(ped) return call("PLAYER::SET_ALL_NEUTRAL_RANDOM_PEDS_FLEE_THIS_FRAME", "h->", ped) end,
    },
    {
        name = "Gator invasion", weight = 1,
        timed = true,
        start = swap_spawns("ped", { "a_c_alligator_01" }, 0.6),
        tick = crowd,
        stop = unswap,
    },
    {
        name = "Frog crossing",
        timed = true,
        weight = 2,
        start = swap_spawns("ped", { "cra_frog_bullamerican_m_00", "cra_frog_treegreenamerican_m_00" }, 0.35),
        stop = unswap,
    },
    {
        name = "Tank traffic", weight = 1,
        timed = true,
        start = swap_spawns("vehicle", { "rhino", "apc", "brigade" }, 1.0),
        tick = crowd,
        stop = unswap,
    },
    {
        name = "Supercar city",
        timed = true,
        start = swap_spawns("vehicle", { "emerus", "furia", "italirsx", "ragno", "tempesta", "thrax", "vitello", "zorrusso" }, 1.0),
        tick = crowd,
        stop = unswap,
    },
    {
        name = "Bike lane",
        timed = true,
        start = swap_spawns("vehicle", { "bmx", "cruiser", "scorcher", "tribike", "mobilityscooter", "wheelchair" }, 1.0),
        tick = crowd,
        stop = unswap,
    },
    {
        name = "Construction zone",
        timed = true,
        start = swap_spawns("vehicle", { "bulldozer", "digger", "dump", "forklift", "tiptruck" }, 1.0),
        tick = crowd,
        stop = unswap,
    },
    {
        name = "Time warp",
        timed = true,
        start = save_clock,
        tick = function(_, _, st, elapsed)
            if pulse(st, elapsed, 0.25) then
                return set_clock(st.clock + elapsed * 360)
            end
        end,
        stop = restore_clock,
    },
    {
        name = "Rough seas",
        timed = true,
        start = function() return call("WATER::_OVERRIDE_OCEAN_BEAUFORT_SCALE", "i32,b->", 12, true) end,
        stop = function() return call("WATER::_OVERRIDE_OCEAN_BEAUFORT_SCALE", "i32,b->", -1, true) end,
    },
    -- Driving only.
    { name = "Nitro kick", needs_vehicle = true, start = function(_, veh) return call("VEHICLE::SET_VEHICLE_FORWARD_SPEED", "h,f32,b->", veh, 55.0, false) end },
    { name = "Bunny hop", needs_vehicle = true, start = function(_, veh) return call("ENTITY::SET_ENTITY_VELOCITY", "h,v3->", veh, 0.0, 0.0, 14.0) end },
    { name = "Car repaired", needs_vehicle = true, start = function(_, veh) return call("VEHICLE::SET_VEHICLE_FIXED", "h->", veh) end },
    {
        name = "Engine failure", weight = 1, limit = 8,
        timed = true,
        needs_vehicle = true,
        target = "vehicle",
        start = function(_, veh, st)
            local ok, running = call("VEHICLE::GET_IS_VEHICLE_ENGINE_RUNNING", "h->b", veh)
            if not ok then
                return false
            end
            st.engine_running = running
            return call("VEHICLE::SET_VEHICLE_ENGINE_ON", "h,b,b,b->", veh, false, true, true)
        end,
        tick = function(_, veh)
            return call("VEHICLE::SET_VEHICLE_ENGINE_ON", "h,b,b,b->", veh, false, true, true)
        end,
        stop = function(_, veh, st)
            return st.engine_running == nil
                or call("VEHICLE::SET_VEHICLE_ENGINE_ON", "h,b,b,b->", veh, st.engine_running, true, false)
        end,
    },
    {
        name = "Floaty car", weight = 1, limit = 8,
        target = "vehicle",
        timed = true,
        needs_vehicle = true,
        start = function(_, veh) return call("VEHICLE::SET_VEHICLE_GRAVITY", "h,b->", veh, false) end,
        stop = function(_, veh)
            if veh then
                return call("VEHICLE::SET_VEHICLE_GRAVITY", "h,b->", veh, true)
            end
        end,
    },
}


type Run = {
    effect: Effect,
    ped: any,
    vehicle: any?,
    left: number,
    state: any,
    stopping: boolean,
}

local active: Run? = nil

local function stop_active(): boolean
    local run = active
    if not run then
        return true
    end
    run.stopping = true
    local stop = run.effect.stop
    if stop then
        local exists: boolean? = true
        if run.effect.target == "ped" then
            exists = entity_exists(run.ped)
        elseif run.effect.target == "vehicle" then
            exists = entity_exists(run.vehicle)
        end
        if exists == nil then
            return false
        end
        if exists then
            local ok, result = pcall(stop, run.ped, run.vehicle, run.state)
            if not ok or result == false then
                return false
            end
        end
    end
    active = nil
    return true
end

local function weighted_pick(roll: number, driving: boolean, exclude: string?, also_exclude: string?): Effect?
    local pool = {}
    local total = 0
    for _, effect in EFFECTS do
        if (driving or not effect.needs_vehicle) and effect.name ~= exclude and effect.name ~= also_exclude then
            total += effect.weight or 4
            table.insert(pool, { effect = effect, ceiling = total })
        end
    end
    for _, entry in pool do
        if roll * total < entry.ceiling then
            return entry.effect
        end
    end
    return nil
end

local function slot_roll(slot: number): number
    local h = bit32.bxor(slot % 4294967296, 0x9E3779B9)
    h = bit32.bxor(h, bit32.rshift(h, 16))
    h = ((h % 65536) * 0x45D9F3B + bit32.rshift(h, 16)) % 4294967296
    return bit32.bxor(h, bit32.rshift(h, 16)) / 4294967296
end

local function effect_for_slot(slot: number): Effect?
    if slot % 2 == 0 then
        return weighted_pick(slot_roll(slot), true, nil, nil)
    end
    -- Odd slots exclude both adjacent even slots. Every client can join mid-cycle
    -- and get the same sequence without storing another client's history.
    local before = weighted_pick(slot_roll(slot - 1), true, nil, nil)
    local after = weighted_pick(slot_roll(slot + 1), true, nil, nil)
    return weighted_pick(slot_roll(slot), true, before and before.name, after and after.name)
end

local function posix_ms(): number?
    local ok, value = call("NETWORK::_GET_POSIX_TIME_MS", "->u64")
    if not ok then
        return nil
    end
    local ms = if type(value) == "string" then tonumber(string.sub(value, 3), 16) else value
    if type(ms) == "number" and ms > 1.6e12 and ms < math.huge then
        return ms
    end
    return nil
end

local function notify(message: string)
    banner, banner_left = message, 4.0
end

local function trigger(effect: Effect?, ped: any, veh: any?)
    if not effect or effect.name == last_effect then
        return
    end
    if effect.needs_vehicle and not veh then
        notify(effect.name .. " (requires driving)")
        return
    end
    if effect.needs_on_foot and not on_foot(ped) then
        notify(effect.name .. " (requires being on foot)")
        return
    end
    if not stop_active() then
        return
    end
    local length = math.min(if synced and not sync_failed then SYNC_DURATION else duration, effect.limit or math.huge)
    local state = { length = length }
    if effect.timed then
        active = { effect = effect, ped = ped, vehicle = veh, left = length, state = state, stopping = false }
    end
    if effect.start then
        local ok, result = pcall(effect.start, ped, veh, state)
        if not ok or result == false then
            stop_active()
            notify(effect.name .. " unavailable")
            return
        end
    end
    last_effect = effect.name
    if not effect.timed then
        notify(effect.name)
    end
    vise.log("chaos_mod: " .. effect.name)
end

local function set_enabled(value: boolean)
    enabled = value
    vise.storage.set("enabled", enabled)
    if not enabled then
        restore_requested = true
    end
    notify(if enabled then "Chaos on" else "Chaos off")
end

vise.on_tick(function(dt: number)
    if vise.input.just_pressed(KEY_TOGGLE) then
        set_enabled(not enabled)
    end
    banner_left = math.max(0, banner_left - dt)
    waiting = not vise.native.available()
    if waiting then
        return
    end
    if restore_requested or not enabled then
        restore_requested = not stop_active()
        until_next, last_slot = interval, nil
        return
    end

    local ped = player()
    local veh = if ped then vehicle(ped) else nil
    waiting = ped == nil
    local run = active
    if run then
        run.left = math.max(0, run.left - dt)
        if run.stopping or run.left == 0 or ped ~= run.ped
            or (run.effect.target == "vehicle" and veh ~= run.vehicle)
            or (run.effect.needs_on_foot and not on_foot(ped)) then
            if not stop_active() then
                return
            end
        elseif run.effect.tick then
            local ok, result = pcall(run.effect.tick, run.ped, run.vehicle, run.state, run.state.length - run.left)
            if not ok or result == false then
                stop_active()
                notify(run.effect.name .. " interrupted")
                return
            end
        end
    end

    if synced and not sync_failed then
        local now = posix_ms()
        if now then
            local slot = math.floor(now / (SYNC_INTERVAL * 1000))
            until_next = (slot + 1) * SYNC_INTERVAL - now / 1000
            local previous = last_slot
            last_slot = slot
            if ped and previous and slot > previous then
                trigger(effect_for_slot(slot), ped, veh)
            end
            return
        end
        sync_failed = true
        until_next = interval
        notify("Synced clock unavailable. Playing solo.")
    end
    if ped then
        until_next -= dt
        if until_next <= 0 then
            until_next = interval
            trigger(weighted_pick(math.random(), veh ~= nil, last_effect, nil), ped, veh)
        end
    end
end)

vise.ui.on_hud(function()
    if not enabled and banner_left <= 0 then
        return
    end
    local x, y, w = 24, 24, 360
    local row = y
    if enabled then
        local window = if synced and not sync_failed then SYNC_INTERVAL else interval
        local label = if synced and not sync_failed then "Next synced effect" else "Next effect"
        local countdown = string.format("%s  %ds", label, math.ceil(math.max(0, until_next)))
        if waiting then
            countdown = "Chaos waiting for gameplay"
        end
        vise.ui.draw_text(x, row, countdown, 1, 1, 1, 1)
        row += 22
        vise.ui.draw_rect(x, row, w, 8, 0.08, 0.08, 0.10, 0.75, 3.0)
        vise.ui.draw_rect(x, row, w * math.clamp(1 - until_next / window, 0, 1), 8, 0.95, 0.25, 0.35, 0.95, 3.0)
        row += 16
        local run = active
        if run then
            local status = if run.stopping then "restoring" else string.format("%ds left", math.ceil(run.left))
            vise.ui.draw_text(x, row, run.effect.name .. "  " .. status, 1, 0.85, 0.2, 1)
            row += 20
        end
    end
    if banner_left > 0 then
        vise.ui.draw_text(x, row, banner, 1, 0.85, 0.2, math.min(1, banner_left))
    end
end)

vise.ui.on_menu(function()
    vise.ui.window("Chaos Mod", function()
        local on, changed = vise.ui.checkbox("Chaos on (F6)", enabled)
        if changed then
            set_enabled(on)
        end
        local iv, c1 = vise.ui.slider_int("Seconds between effects", interval, 10, 120)
        if c1 then
            interval = iv
            until_next = math.min(until_next, interval)
            vise.storage.set("interval", interval)
        end
        local du, c2 = vise.ui.slider_int("Effect length (s)", duration, 5, 60)
        if c2 then
            duration = du
            vise.storage.set("duration", duration)
        end
        local sy, c3 = vise.ui.checkbox("Same chaos as other players (every 30 s)", synced)
        if c3 then
            synced, sync_failed, last_slot = sy, false, nil
            restore_requested = true
            vise.storage.set("synced", synced)
        end
        if enabled and (not synced or sync_failed) and vise.ui.button("Trigger one now") then
            until_next = 0
        end
        vise.ui.text(string.format("%d effects", #EFFECTS))
    end)
end)

vise.events.on("vise.mods.restore_all", function()
    restore_requested = true
end)

-- VISE dispatches reload/removal unload handlers in its native-safe tick context.
vise.on_unload(function(reason: string)
    if reason ~= "shutdown" and not stop_active() then
        vise.log("chaos_mod: could not restore the active effect during unload")
    end
end)
