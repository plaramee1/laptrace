-- laptrace ghost (#205): draw a chosen lap as a translucent car on track,
-- time-synced to the player's own lap timer (both start at the timing line).
--
-- Which lap is chosen in laptrace (Settings → Ghost in AC). Every few seconds
-- the app asks the server which lap fits this track and car:
--   GET /api/cspghost/pick?track=&layout=&car=   ->  "lap <id> <ms> <label>" | "none <reason>"
-- and, when that changes, downloads the lap's path once:
--   GET /api/cspghost/lap/<id>  ->  "laptrace-ghost 1 <id> <ms> <n>" + n lines "t x y z"
-- (crates/server/src/cspghost.rs).
--
-- The parsing, the lookup and the visibility rule are plain Lua with no CSP
-- calls, so csp-app/test/ghost_test.lua runs them under luajit. Only
-- M.update and M.draw touch CSP (web.*, ac.*, render.*, vec3, rgbm).

local M = {}

M.BASE = 'http://127.0.0.1:8420'
M.POLL_S = 5
M.AHEAD_MS = 4000   -- trail drawn ahead of the ghost
M.BEHIND_MS = 1000  -- and behind it
M.LENGTH, M.WIDTH, M.HEIGHT = 4.2, 1.8, 1.1
M.BELOW = 0.45      -- the recorded point is about the car's centre of mass

-- "lap 123 58123 My best" -> {id=123, lapMs=58123, label="My best"}
-- "none <reason>"         -> nil, reason
function M.parsePick(text)
  if type(text) ~= 'string' then return nil, 'no answer' end
  local id, ms, label = text:match('^lap (%d+) (%-?%d+) ?([^\n]*)')
  if id then return { id = tonumber(id), lapMs = tonumber(ms), label = label } end
  local reason = text:match('^none ([^\n]*)')
  return nil, reason or 'bad answer'
end

-- The lap's path as parallel arrays t, x, y, z (1-based), time increasing.
function M.parsePath(text)
  if type(text) ~= 'string' then return nil, 'no answer' end
  local id, ms, n = text:match('^laptrace%-ghost 1 (%d+) (%-?%d+) (%d+)')
  if not id then return nil, 'bad header' end
  local p = { id = tonumber(id), lapMs = tonumber(ms), t = {}, x = {}, y = {}, z = {}, n = 0 }
  local last = -math.huge
  for t, x, y, z in text:gmatch('\n(%-?[%d.]+) (%-?[%d.]+) (%-?[%d.]+) (%-?[%d.]+)') do
    t = tonumber(t)
    if t and t > last then
      local k = p.n + 1
      p.t[k], p.x[k], p.y[k], p.z[k] = t, tonumber(x), tonumber(y), tonumber(z)
      p.n, last = k, t
    end
  end
  if p.n < 2 then return nil, 'too few points' end
  if p.n ~= tonumber(n) then return nil, 'cut short (' .. p.n .. ' of ' .. n .. ')' end
  return p
end

-- Index i with t[i] <= tMs < t[i+1] (clamped to 1 .. n-1), by bisection.
function M.locate(p, tMs)
  local lo, hi = 1, p.n
  if tMs <= p.t[1] then return 1 end
  if tMs >= p.t[hi] then return hi - 1 end
  while hi - lo > 1 do
    local mid = math.floor((lo + hi) / 2)
    if p.t[mid] <= tMs then lo = mid else hi = mid end
  end
  return lo
end

-- Position and heading (unit vector in x/z) at a lap time.
-- Returns x, y, z, fx, fz. Clamped at the ends of the lap.
function M.at(p, tMs)
  local i = M.locate(p, tMs)
  local t0, t1 = p.t[i], p.t[i + 1]
  local f = (tMs - t0) / (t1 - t0)
  if f < 0 then f = 0 elseif f > 1 then f = 1 end
  local x = p.x[i] + (p.x[i + 1] - p.x[i]) * f
  local y = p.y[i] + (p.y[i + 1] - p.y[i]) * f
  local z = p.z[i] + (p.z[i + 1] - p.z[i]) * f
  -- Heading over a wider window than one step, so recording jitter
  -- does not make the car twitch.
  local a, b = math.max(1, i - 2), math.min(p.n, i + 3)
  local fx, fz = p.x[b] - p.x[a], p.z[b] - p.z[a]
  local len = math.sqrt(fx * fx + fz * fz)
  if len < 1e-3 then fx, fz = 0, 1 else fx, fz = fx / len, fz / len end
  return x, y, z, fx, fz
end

-- Points of the path between two lap times (for the trail), as {x, y, z} triples.
function M.span(p, fromMs, toMs)
  local out = {}
  local x, y, z = M.at(p, fromMs)
  out[1] = { x, y, z }
  local i = M.locate(p, fromMs) + 1
  while i <= p.n and p.t[i] < toMs do
    out[#out + 1] = { p.x[i], p.y[i], p.z[i] }
    i = i + 1
  end
  x, y, z = M.at(p, toMs)
  out[#out + 1] = { x, y, z }
  return out
end

-- Whether to show the ghost, and at what lap time.
-- car: {lapCount, lapTimeMs, inPitlane}. The ghost starts at the timing line,
-- so it shows only on a lap that began there: from the first completed lap on
-- (the out-lap timer runs from the pit exit), never in the pit lane.
-- After the ghost finishes, it waits at the line until the player's lap ends.
function M.ghostTime(car, p)
  if not p or not car then return nil end
  if car.inPitlane then return nil end
  if (car.lapCount or 0) < 1 then return nil end
  local t = car.lapTimeMs or 0
  if t < 0 then return nil end
  return math.min(t, p.t[p.n])
end

-- Driver's left in AC's left-handed world is (fz, -fx).
function M.corners(x, y, z, fx, fz)
  local hl, hw = M.LENGTH / 2, M.WIDTH / 2
  local lx, lz = fz, -fx
  local function pt(a, b) return x + fx * a + lx * b, z + fz * a + lz * b end
  local flx, flz = pt(hl, hw)
  local frx, frz = pt(hl, -hw)
  local rrx, rrz = pt(-hl, -hw)
  local rlx, rlz = pt(-hl, hw)
  return { { flx, flz }, { frx, frz }, { rrx, rrz }, { rlx, rlz } }, y - M.BELOW, y - M.BELOW + M.HEIGHT
end

-- ---------------------------------------------------------------------------
-- CSP glue below: only called inside AC.

local state = { pick = nil, path = nil, reason = nil, busy = false, wait = 0, warned = nil }
M.state = state

local function where()
  local track = (ac.getTrackID and ac.getTrackID()) or ''
  local layout = (ac.getTrackLayout and ac.getTrackLayout()) or ''
  local car = (ac.getCarID and ac.getCarID(0)) or ''
  local enc = function(s) return (s.urlEncode and s:urlEncode()) or s end
  return string.format('track=%s&layout=%s&car=%s', enc(track), enc(layout), enc(car))
end

local function say(reason)
  if reason ~= state.warned then
    state.warned = reason
    ac.log('laptrace ghost: ' .. tostring(reason))
  end
end

local function fetchPath(id)
  state.busy = true
  web.get(M.BASE .. '/api/cspghost/lap/' .. id, function(err, res)
    state.busy = false
    if err or not res or res.status ~= 200 then return say('lap ' .. id .. ': ' .. tostring(err or (res and res.status))) end
    local p, why = M.parsePath(res.body)
    if not p then return say('lap ' .. id .. ': ' .. why) end
    state.path = p
    say('showing lap ' .. id .. ' (' .. (state.pick and state.pick.label or '') .. ')')
  end)
end

function M.update(dt)
  if not web or not web.get then return end
  state.wait = state.wait - dt
  if state.busy or state.wait > 0 then return end
  state.wait = M.POLL_S
  state.busy = true
  web.get(M.BASE .. '/api/cspghost/pick?' .. where(), function(err, res)
    state.busy = false
    if err or not res or res.status ~= 200 then
      return say('laptrace not reachable: ' .. tostring(err or (res and res.status)))
    end
    local pick, reason = M.parsePick(res.body)
    state.pick, state.reason = pick, reason
    if not pick then
      state.path = nil
      return say(reason)
    end
    if not state.path or state.path.id ~= pick.id then fetchPath(pick.id) end
  end)
end

local TRAIL = nil

function M.draw()
  local p = state.path
  if not p then return end
  local c = ac.getCar(0)
  if not c then return end
  local t = M.ghostTime({ lapCount = c.lapCount, lapTimeMs = c.lapTimeMs, inPitlane = c.isInPitlane }, p)
  if not t then return end
  TRAIL = TRAIL or rgbm(0.35, 0.75, 1, 0.8)

  local x, y, z, fx, fz = M.at(p, t)
  -- Fade out when the player's own car is inside the ghost.
  local dx, dz = c.position.x - x, c.position.z - z
  local near = math.sqrt(dx * dx + dz * dz)
  local fade = math.min(1, math.max(0.15, (near - 1) / 5))

  render.setBlendMode(render.BlendMode.BlendAccurate)
  render.setDepthMode(render.DepthMode.ReadOnlyLessEqual)
  render.setCullMode(render.CullMode.None)

  -- Trail: the ghost's line ahead (and a short tail), slightly above the road.
  local pts = M.span(p, math.max(p.t[1], t - M.BEHIND_MS), math.min(p.t[p.n], t + M.AHEAD_MS))
  for k = 1, #pts - 1 do
    local a, b = pts[k], pts[k + 1]
    render.debugLine(vec3(a[1], a[2] - M.BELOW + 0.1, a[3]), vec3(b[1], b[2] - M.BELOW + 0.1, b[3]), TRAIL)
  end

  -- Body: a translucent car-sized box, nose along the heading.
  local q, y0, y1 = M.corners(x, y, z, fx, fz)
  local col = rgbm(0.35, 0.75, 1, 0.35 * fade)
  local lo, hi = {}, {}
  for k = 1, 4 do
    lo[k] = vec3(q[k][1], y0, q[k][2])
    hi[k] = vec3(q[k][1], y1, q[k][2])
  end
  render.quad(hi[1], hi[2], hi[3], hi[4], col)          -- roof
  for k = 1, 4 do
    local n = k % 4 + 1
    render.quad(lo[k], lo[n], hi[n], hi[k], col)        -- sides
  end
  -- Nose marker, so the direction reads at a glance.
  render.debugLine(vec3(x, y1, z), vec3(x + fx * M.LENGTH * 0.6, y1, z + fz * M.LENGTH * 0.6), TRAIL)
  if state.pick then
    render.debugText(vec3(x, y1 + 0.6, z), state.pick.label, TRAIL, 0.8)
  end
end

return M
