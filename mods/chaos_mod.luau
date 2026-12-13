-- Chaos Mod for GTA VI 1.0.2.1 under VISE (victory-scarlett-play).
-- Every so often a random effect hits: you (wanted levels, low gravity, ...) or the world around you (a tornado,
-- flying or exploding traffic, tanks or alligators replacing what spawns, panic, ...). A bar at the top of the
-- screen counts down to the next one.
--
-- F6: chaos on / off.  Settings (interval, effect length, on/off, same chaos as others): F4 menu.
--
-- "Same chaos as other players": every player who ticks it gets the same effect at the same moment, every
-- SYNC_INTERVAL seconds. The effect is picked from the real time (the game's POSIX clock), so it needs no server
-- change and works on any SixM server, as long as the players' PC clocks are right (Windows keeps them within a
-- second). World effects then hit each player's own surroundings at once.
--
-- Online (SixM): effects run in your own game only: your player, your car and the traffic and people your game
-- simulates. Other players are never touched; each player who runs it gets their own chaos.
-- Natives come from VISE's examples and its verified 1.0.2.1 list; model names from VISE's menu catalogue.

local KEY_TOGGLE = "F6"

local enabled = vise.storage.get("enabled") ~= false
local interval = tonumber(vise.storage.get("interval")) or 30 -- seconds between effects
local duration = tonumber(vise.storage.get("duration")) or 20 -- seconds a timed effect lasts
local synced = vise.storage.get("synced") == true
local SYNC_INTERVAL, SYNC_DURATION = 30, 20 -- fixed, so every player's game agrees
local last_slot: number? = nil
local sync_failed = false

local until_next = interval
local active = {} -- { effect, left }
local recent = {} -- names of the last few effects, not repeated
local banner, banner_left = "", 0.0

local function call(name: string, sig: string, ...: any): (boolean, ...any)
    return pcall(vise.native.call, name, sig, ...)
end

local function player(): any?
    local ok, ped = call("PLAYER::PLAYER_PED_ID", "->h")
    if ok and vise.native.handle_valid(ped) then
        return ped
    end
    return nil
end

local function vehicle(ped: any): any?
    local ok, veh = call("PED::GET_VEHICLE_PED_IS_USING", "h,b->h", ped, false)
    if ok and vise.native.handle_valid(veh) then
        local ok_e, exists = call("ENTITY::DOES_ENTITY_EXIST", "h->b", veh)
        if ok_e and exists then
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
    return nil
end

local function weather(key: string)
    local h = vise.joaat(key)
    call("MISC::SET_CURR_WEATHER_STATE", "u32,u32,f32,b->", h, h, 0.0, true)
end

local function natural_weather()
    call("MISC::CLEAR_OVERRIDE_WEATHER", "->")
    call("MISC::CLEAR_WEATHER_TYPE_PERSIST", "->")
    call("MISC::_SET_WEATHER_TYPE_FROZEN", "b->", false)
    call("MISC::SET_WIND_SPEED", "f32->", -1.0)
    call("WATER::_OVERRIDE_OCEAN_BEAUFORT_SCALE", "i32,b->", 0, false)
end

local function boom_near(ped: any, dist: number, kind: number, scale: number)
    local x, y, z = coords(ped)
    if not x then
        return
    end
    local a = math.random() * math.pi * 2
    call("FIRE::ADD_EXPLOSION", "v3,i32,f32,b,b,f32->", x + math.cos(a) * dist, y + math.sin(a) * dist, z, kind, scale, true, false, 0.5)
end

-- Up to `n` vehicles near you other than your own (sampled with GET_CLOSEST_VEHICLE around you).
local function nearby_vehicles(ped: any, own: any?, n: number): { any }
    local x, y, z = coords(ped)
    local found = {}
    if not x then
        return found
    end
    for _ = 1, n * 3 do
        local a, d = math.random() * math.pi * 2, 8.0 + math.random() * 45.0
        local ok, v = call("VEHICLE::GET_CLOSEST_VEHICLE", "v3,f32,u64,i32->h", x + math.cos(a) * d, y + math.sin(a) * d, z, 20.0, 0, 70)
        if ok and vise.native.handle_valid(v) and v ~= own and not table.find(found, v) then
            table.insert(found, v)
            if #found >= n then
                break
            end
        end
    end
    return found
end

-- A spawn rule while the effect runs (VISE swaps the model of every ped or vehicle the game spawns).
local function swap_spawns(kind: string, pool: { string }, chance: number): (any) -> ()
    return function(_, _, st)
        if vise.spawn.available() then
            local hashes = {}
            for _, name in pool do
                table.insert(hashes, vise.mm3_64(name)) -- GTA VI model keys are 64-bit MurmurHash3 of the name
            end
            local token = vise.spawn.add_rule({ kind = kind, action = "replace", replace_with = hashes, chance = chance })
            if token then
                st.token = token
            end
        end
    end
end

local function unswap(_, _, st)
    if st.token then
        vise.spawn.remove(st.token)
    end
end

local function crowd()
    call("VEHICLE::SET_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME", "f32->", 2.0)
    call("PED::SET_PED_DENSITY_MULTIPLIER_THIS_FRAME", "f32->", 2.0)
end

-- start(ped, veh, st), tick(ped, veh, st) every frame while active, stop(ped, veh, st); `st` is the effect's own
-- table for this run. `timed` effects last `duration`.
-- `needs_vehicle` effects are only picked while you drive.
type Effect = {
    name: string,
    timed: boolean?,
    needs_vehicle: boolean?,
    start: ((any, any?, any) -> ())?,
    tick: ((any, any?, any) -> ())?,
    stop: ((any, any?, any) -> ())?,
}

local EFFECTS: { Effect } = {
    { name = "Wanted: 3 stars", start = function(ped) call("PLAYER::SET_PLAYER_WANTED_LEVEL", "h,i32->", ped, 3) end },
    { name = "Wanted: 5 stars", start = function(ped) call("PLAYER::SET_PLAYER_WANTED_LEVEL", "h,i32->", ped, 5) end },
    { name = "Never wanted", start = function(ped) call("PLAYER::CLEAR_PLAYER_WANTED_LEVEL", "h->", ped) end },
    {
        name = "Cops look away",
        timed = true,
        start = function(ped) call("PLAYER::SET_POLICE_IGNORE_PLAYER", "h,b->", ped, true) end,
        stop = function(ped) call("PLAYER::SET_POLICE_IGNORE_PLAYER", "h,b->", ped, false) end,
    },
    { name = "Close call", start = function(ped) boom_near(ped, 9.0, 0, 1.0) end },
    {
        name = "Fireworks",
        timed = true,
        tick = function(ped)
            if math.random() < 0.04 then
                boom_near(ped, 15.0 + math.random() * 15.0, 0, 0.6)
            end
        end,
    },
    {
        name = "Lightning storm",
        timed = true,
        start = function() weather("thunder") end,
        tick = function(ped)
            if math.random() < 0.02 then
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
        name = "Hurricane",
        timed = true,
        start = function()
            weather("hurricane")
            call("MISC::SET_WIND_SPEED", "f32->", 28.0)
            call("WATER::_OVERRIDE_OCEAN_BEAUFORT_SCALE", "i32,b->", 12, true)
        end,
        stop = natural_weather,
    },
    { name = "Sunny day", start = function() weather("sunny") end },
    { name = "Midnight", start = function() call("CLOCK::SET_CLOCK_TIME", "i32,i32,i32,b->", 0, 0, 0, false) end },
    { name = "High noon", start = function() call("CLOCK::SET_CLOCK_TIME", "i32,i32,i32,b->", 12, 0, 0, false) end },
    {
        name = "Slow motion",
        timed = true,
        start = function() call("MISC::SET_TIME_SCALE", "f32->", 0.4) end,
        stop = function() call("MISC::SET_TIME_SCALE", "f32->", 1.0) end,
    },
    {
        name = "Moon gravity",
        timed = true,
        start = function(ped) call("ENTITY::SET_ENTITY_HAS_GRAVITY", "h,b->", ped, false) end,
        stop = function(ped) call("ENTITY::SET_ENTITY_HAS_GRAVITY", "h,b->", ped, true) end,
    },
    { name = "Yeet", start = function(ped) call("ENTITY::SET_ENTITY_VELOCITY", "h,v3->", ped, 0.0, 0.0, 22.0) end },
    {
        name = "Invincible",
        timed = true,
        start = function(ped) call("ENTITY::SET_ENTITY_INVINCIBLE", "h,b->", ped, true) end,
        stop = function(ped) call("ENTITY::SET_ENTITY_INVINCIBLE", "h,b->", ped, false) end,
    },
    {
        name = "Infinite ammo",
        timed = true,
        start = function(ped) call("WEAPON::_SET_PED_INFINITE_AMMO_CLIP", "h,b->", ped, true) end,
        stop = function(ped) call("WEAPON::_SET_PED_INFINITE_AMMO_CLIP", "h,b->", ped, false) end,
    },
    {
        name = "Ghost",
        timed = true,
        start = function(ped) call("ENTITY::SET_ENTITY_ALPHA", "h,i32,b->", ped, 70, false) end,
        stop = function(ped) call("ENTITY::RESET_ENTITY_ALPHA", "h->", ped) end,
    },
    {
        name = "Sonic legs",
        timed = true,
        tick = function(ped) call("PED::SET_PED_MOVE_RATE_OVERRIDE", "h,f32->", ped, 1.45) end,
        stop = function(ped) call("PED::SET_PED_MOVE_RATE_OVERRIDE", "h,f32->", ped, 1.0) end,
    },
    {
        name = "Rush hour",
        timed = true,
        start = function() call("VEHICLE::_SET_VEHICLE_DENSITY_MULTIPLIER_CAP", "f32->", 3.0) end,
        tick = function()
            call("VEHICLE::SET_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME", "f32->", 3.0)
            call("PED::SET_PED_DENSITY_MULTIPLIER_THIS_FRAME", "f32->", 3.0)
        end,
        stop = function() call("VEHICLE::_SET_VEHICLE_DENSITY_MULTIPLIER_CAP", "f32->", 1.0) end,
    },
    {
        name = "Ghost town",
        timed = true,
        tick = function()
            call("VEHICLE::SET_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME", "f32->", 0.0)
            call("PED::SET_PED_DENSITY_MULTIPLIER_THIS_FRAME", "f32->", 0.0)
        end,
    },
    { name = "Payday", start = function() call("VISE::_ADD_CASH", "u32,i64->i64", 0x96F2DE61, 5000) end },
    -- The world around you.
    {
        name = "Tornado",
        timed = true,
        start = function(ped, _, st)
            local x, y, z = coords(ped)
            local ok_f, fx, fy = call("ENTITY::GET_ENTITY_FORWARD_VECTOR", "h->v3", ped)
            if x and ok_f then
                local ok, id = call("PED::CREATE_GRAVITY_WELL", "i32,h,f32,f32,f32,f32,f32,f32,b->i32", 0, ped, x + fx * 25.0, y + fy * 25.0, z, 40.0, 65.0, duration, true)
                if ok then
                    st.well = id
                end
            end
        end,
        stop = function(_, _, st)
            if st.well then
                call("PED::_DELETE_GRAVITY_WELL", "i32,i32->", 0, st.well)
            end
        end,
    },
    {
        name = "Traffic takes flight",
        start = function(ped, veh)
            for _, v in nearby_vehicles(ped, veh, 8) do
                call("ENTITY::SET_ENTITY_VELOCITY", "h,v3->", v, 0.0, 0.0, 18.0)
            end
        end,
    },
    {
        name = "Exploding traffic",
        start = function(ped, veh)
            for _, v in nearby_vehicles(ped, veh, 3) do
                local x, y, z = coords(v)
                if x then
                    call("FIRE::ADD_EXPLOSION", "v3,i32,f32,b,b,f32->", x, y, z, 0, 1.0, true, false, 0.4)
                end
            end
        end,
    },
    {
        name = "Zero-g traffic",
        timed = true,
        start = function(ped, veh, st)
            st.cars = nearby_vehicles(ped, veh, 10)
            for _, v in st.cars do
                call("VEHICLE::SET_VEHICLE_GRAVITY", "h,b->", v, false)
                call("ENTITY::SET_ENTITY_VELOCITY", "h,v3->", v, 0.0, 0.0, 3.0)
            end
        end,
        stop = function(_, _, st)
            for _, v in st.cars or {} do
                call("VEHICLE::SET_VEHICLE_GRAVITY", "h,b->", v, true)
            end
        end,
    },
    {
        name = "Traffic freeze",
        timed = true,
        start = function(ped, veh, st)
            st.cars = nearby_vehicles(ped, veh, 12)
            for _, v in st.cars do
                call("ENTITY::FREEZE_ENTITY_POSITION", "h,b->", v, true)
            end
        end,
        stop = function(_, _, st)
            for _, v in st.cars or {} do
                call("ENTITY::FREEZE_ENTITY_POSITION", "h,b->", v, false)
            end
        end,
    },
    {
        name = "Road rage",
        timed = true,
        tick = function(ped, veh, st)
            st.t = (st.t or 0) + 1
            if st.t % 90 == 1 then
                for _, v in nearby_vehicles(ped, veh, 6) do
                    call("VEHICLE::SET_VEHICLE_FORWARD_SPEED", "h,f32,b->", v, 40.0, false)
                end
            end
        end,
    },
    {
        name = "Mass panic",
        timed = true,
        tick = function(ped) call("PLAYER::SET_ALL_NEUTRAL_RANDOM_PEDS_FLEE_THIS_FRAME", "h->", ped) end,
    },
    {
        name = "Gator invasion",
        timed = true,
        start = swap_spawns("ped", { "a_c_alligator_01" }, 0.6),
        tick = crowd,
        stop = unswap,
    },
    {
        name = "Tank traffic",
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
        tick = function(_, _, st)
            st.m = ((st.m or -1) + 1) % 1440
            if not st.h then
                local ok_h, h = call("CLOCK::GET_CLOCK_HOURS", "->i32")
                local ok_m, m = call("CLOCK::GET_CLOCK_MINUTES", "->i32")
                st.base = (ok_h and ok_m) and (h * 60 + m) or 0
                st.h = true
            end
            local t = (st.base + st.m * 2) % 1440
            call("CLOCK::SET_CLOCK_TIME", "i32,i32,i32,b->", t // 60, t % 60, 0, false)
        end,
    },
    {
        name = "Rough seas",
        timed = true,
        start = function() call("WATER::_OVERRIDE_OCEAN_BEAUFORT_SCALE", "i32,b->", 12, true) end,
        stop = function() call("WATER::_OVERRIDE_OCEAN_BEAUFORT_SCALE", "i32,b->", 0, false) end,
    },
    -- Driving only.
    { name = "Nitro kick", needs_vehicle = true, start = function(_, veh) call("VEHICLE::SET_VEHICLE_FORWARD_SPEED", "h,f32,b->", veh, 55.0, false) end },
    { name = "Bunny hop", needs_vehicle = true, start = function(_, veh) call("ENTITY::SET_ENTITY_VELOCITY", "h,v3->", veh, 0.0, 0.0, 14.0) end },
    { name = "Car repaired", needs_vehicle = true, start = function(_, veh) call("VEHICLE::SET_VEHICLE_FIXED", "h->", veh) end },
    {
        name = "Engine failure",
        timed = true,
        needs_vehicle = true,
        tick = function(_, veh)
            if veh then
                call("VEHICLE::SET_VEHICLE_ENGINE_ON", "h,b,b,b->", veh, false, true, true)
            end
        end,
        stop = function(_, veh)
            if veh then
                call("VEHICLE::SET_VEHICLE_ENGINE_ON", "h,b,b,b->", veh, true, true, false)
            end
        end,
    },
    {
        name = "Floaty car",
        timed = true,
        needs_vehicle = true,
        start = function(_, veh) call("VEHICLE::SET_VEHICLE_GRAVITY", "h,b->", veh, false) end,
        stop = function(_, veh)
            if veh then
                call("VEHICLE::SET_VEHICLE_GRAVITY", "h,b->", veh, true)
            end
        end,
    },
}

local function is_active(e: Effect): boolean
    for _, a in active do
        if a.effect == e then
            return true
        end
    end
    return false
end

local function pick(in_vehicle: boolean): Effect?
    local pool = {}
    for _, e in EFFECTS do
        if (in_vehicle or not e.needs_vehicle) and not table.find(recent, e.name) and not is_active(e) then
            table.insert(pool, e)
        end
    end
    if #pool == 0 then
        return nil
    end
    return pool[math.random(#pool)]
end

local function stop_all()
    local ped = player()
    for _, a in active do
        if a.effect.stop and ped then
            a.effect.stop(ped, a.vehicle, a.st)
        end
    end
    active = {}
end

-- Milliseconds since 1970 from the game's clock, or nil (the native is in VISE's list but not yet verified).
local function posix_ms(): number?
    local ok, v = call("NETWORK::_GET_POSIX_TIME_MS", "->u64")
    local n = ok and tonumber(v) or nil
    if n and n > 1.6e12 then -- after 2020: a real clock
        return n
    end
    return nil
end

-- The same effect for the same time slot on every PC: a fixed mix of the slot number, never Luau's own random.
local function effect_for_slot(slot: number): Effect
    local h = bit32.bxor(slot % 4294967296, 0x9E3779B9)
    h = bit32.bxor(h, bit32.rshift(h, 16))
    h = ((h % 65536) * 0x45D9F3B + bit32.rshift(h, 16)) % 4294967296 -- stays below 2^53: exact on every PC
    h = bit32.bxor(h, bit32.rshift(h, 16))
    return EFFECTS[h % #EFFECTS + 1]
end

local function trigger(chosen: Effect?)
    local ped = player()
    if not ped then
        return
    end
    local veh = vehicle(ped)
    local e = chosen or pick(veh ~= nil)
    if not e then
        return
    end
    if e.needs_vehicle and not veh then
        banner, banner_left = e.name .. " (missed: on foot)", 4.0
        return
    end
    if is_active(e) then
        return
    end
    table.insert(recent, e.name)
    if #recent > 6 then
        table.remove(recent, 1)
    end
    local st = {}
    if e.start then
        e.start(ped, veh, st)
    end
    if e.timed then
        -- The vehicle is kept so the effect is undone on that car even after you leave it.
        table.insert(active, { effect = e, left = if synced then SYNC_DURATION else duration, vehicle = veh, st = st })
    end
    banner, banner_left = e.name, 4.0
    vise.log("chaos_mod: " .. e.name)
end

vise.on_tick(function(dt: number)
    if vise.input.just_pressed(KEY_TOGGLE) then
        enabled = not enabled
        vise.storage.set("enabled", enabled)
        banner, banner_left = enabled and "Chaos on" or "Chaos off", 2.5
        if not enabled and vise.native.available() then
            stop_all()
        end
    end
    banner_left = math.max(0.0, banner_left - dt)
    if not enabled or not vise.native.available() then
        return
    end
    local ped = player()
    if not ped then
        return
    end
    for i = #active, 1, -1 do
        local a = active[i]
        a.left -= dt
        if a.left <= 0 then
            if a.effect.stop then
                a.effect.stop(ped, a.vehicle, a.st)
            end
            table.remove(active, i)
        elseif a.effect.tick then
            a.effect.tick(ped, a.vehicle, a.st)
        end
    end
    if synced and not sync_failed then
        local now = posix_ms()
        if not now then
            sync_failed = true
            banner, banner_left = "Same chaos: no game clock here, playing solo", 6.0
            return
        end
        local slot = math.floor(now / (SYNC_INTERVAL * 1000))
        until_next = (slot + 1) * SYNC_INTERVAL - now / 1000
        if last_slot and slot ~= last_slot then
            trigger(effect_for_slot(slot))
        end
        last_slot = slot
        return
    end
    until_next -= dt
    if until_next <= 0 then
        until_next = interval
        trigger()
    end
end)

vise.ui.on_hud(function()
    if not enabled and banner_left <= 0 then
        return
    end
    local x, y, w = 24, 24, 360
    if enabled then
        vise.ui.draw_rect(x, y, w, 8, 0.08, 0.08, 0.10, 0.75, 3.0)
        vise.ui.draw_rect(x, y, w * math.clamp(1 - until_next / (if synced and not sync_failed then SYNC_INTERVAL else interval), 0, 1), 8, 0.95, 0.25, 0.35, 0.95, 3.0)
        local row = y + 16
        for _, a in active do
            vise.ui.draw_text(x, row, string.format("%s  %ds", a.effect.name, math.ceil(a.left)), 1, 1, 1, 0.9)
            row += 20
        end
    end
    if banner_left > 0 then
        vise.ui.draw_text(x, y + 16 + #active * 20 + 6, banner, 1.0, 0.85, 0.2, math.min(1.0, banner_left))
    end
end)

vise.ui.on_menu(function()
    vise.ui.window("Chaos Mod", function()
        local on, changed = vise.ui.checkbox("Chaos on (F6)", enabled)
        if changed then
            enabled = on
            vise.storage.set("enabled", enabled)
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
            vise.storage.set("synced", synced)
        end
        if not synced and vise.ui.button("Trigger one now") then
            until_next = 0
        end
        vise.ui.text(string.format("%d effects", #EFFECTS))
    end)
end)

vise.events.on("vise.mods.restore_all", function()
    stop_all()
end)

vise.on_unload(function(reason: string)
    if reason ~= "shutdown" then
        stop_all()
    end
end)
