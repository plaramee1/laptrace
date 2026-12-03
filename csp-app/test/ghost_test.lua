-- Tests for csp-app/laptrace/ghost.lua (#205), run outside AC:
--   luajit csp-app/test/ghost_test.lua [pick.txt lap.txt]
-- With two files (answers saved from a running server's /api/cspghost/pick
-- and /api/cspghost/lap/<id>), it also parses those and draws one frame.
-- Lives outside csp-app/laptrace/ so the installer never copies it into AC.

local dir = arg[0]:match('^(.*)/test/[^/]*$') or 'csp-app'
package.path = dir .. '/laptrace/?.lua;' .. package.path
local G = require('ghost')

local failures, count = 0, 0
local function check(name, cond, detail)
  count = count + 1
  if not cond then
    failures = failures + 1
    print('FAIL ' .. name .. (detail and (': ' .. tostring(detail)) or ''))
  end
end
local function near(a, b, eps) return math.abs(a - b) <= (eps or 1e-6) end

-- A 10 s lap around a 300 m circle, 20 Hz.
local function circleText(id, n)
  local lines = { string.format('laptrace-ghost 1 %d 10000 %d', id, n) }
  for i = 0, n - 1 do
    local f = i / (n - 1)
    lines[#lines + 1] = string.format('%.0f %.2f %.2f %.2f', f * 10000, math.cos(f * 2 * math.pi) * 300, 12.5, math.sin(f * 2 * math.pi) * 300)
  end
  return table.concat(lines, '\n') .. '\n'
end

-- parsePick
do
  local p = G.parsePick('lap 123 58123 My best\n')
  check('pick id', p and p.id == 123 and p.lapMs == 58123 and p.label == 'My best')
  local q = G.parsePick('lap 7 61000 RL driver (ks_porsche)\n')
  check('pick label with spaces', q and q.label == 'RL driver (ks_porsche)')
  local none, why = G.parsePick('none no valid lap of yours in this car here yet\n')
  check('pick none', none == nil and why == 'no valid lap of yours in this car here yet', why)
  local _, bad = G.parsePick('<html>')
  check('pick garbage', bad == 'bad answer')
  local _, nothing = G.parsePick(nil)
  check('pick nil', nothing == 'no answer')
end

-- parsePath
do
  local p, why = G.parsePath(circleText(5, 201))
  check('path parses', p ~= nil, why)
  check('path header', p.id == 5 and p.lapMs == 10000 and p.n == 201)
  check('path first point', p.t[1] == 0 and near(p.x[1], 300) and near(p.y[1], 12.5) and near(p.z[1], 0))
  local _, short = G.parsePath('laptrace-ghost 1 5 10000 3\n0 1 2 3\n50 1 2 3\n')
  check('path cut short', short and short:match('cut short'), short)
  local _, hdr = G.parsePath('nope')
  check('path bad header', hdr == 'bad header')
  local q = G.parsePath('laptrace-ghost 1 1 100 3\n0 0 0 0\n50 1 0 0\n50 9 9 9\n')
  check('path drops time going back', q == nil) -- 2 kept of 3 announced
  local neg = G.parsePath('laptrace-ghost 1 1 100 2\n0 -1.5 -2 -3.25\n50 1 0 0\n')
  check('path negative coords', neg and near(neg.x[1], -1.5) and near(neg.z[1], -3.25))
end

-- locate / at
do
  local p = G.parsePath(circleText(5, 201)) -- points every 50 ms
  check('locate start', G.locate(p, -100) == 1)
  check('locate end', G.locate(p, 99999) == 200)
  check('locate middle', G.locate(p, 1025) == 21) -- t[21] = 1000
  check('locate exact', G.locate(p, 1000) == 21)
  local x, y, z, fx, fz = G.at(p, 0)
  check('at start', near(x, 300) and near(z, 0) and near(y, 12.5))
  -- Counter-clockwise in x/z from (300, 0): heading starts along +z.
  check('heading at start', near(fx, 0, 0.05) and near(fz, 1, 0.01), fx .. ',' .. fz)
  local x2, _, z2 = G.at(p, 2500) -- a quarter lap
  check('at quarter', near(x2, 0, 0.5) and near(z2, 300, 0.5), x2 .. ',' .. z2)
  local xm = G.at(p, 1025)
  local xa, xb = p.x[21], p.x[22]
  check('interpolates', near(xm, xa + (xb - xa) * 0.5, 1e-3))
  local xe, _, ze = G.at(p, 20000)
  check('clamped at end', near(xe, 300, 0.01) and near(ze, 0, 0.01))
  local len = math.sqrt(fx * fx + fz * fz)
  check('heading unit', near(len, 1, 1e-9))
end

-- span (trail)
do
  local p = G.parsePath(circleText(5, 201))
  local pts = G.span(p, 1010, 1290)
  check('span ends interpolated', #pts == 7, #pts) -- 1010, 1050..1250 (5), 1290
  local x = G.at(p, 1290)
  check('span last is end time', near(pts[#pts][1], x))
end

-- ghostTime: only on a lap begun at the line, never in the pits.
do
  local p = G.parsePath(circleText(5, 201))
  check('hidden on out lap', G.ghostTime({ lapCount = 0, lapTimeMs = 3000 }, p) == nil)
  check('hidden in pit lane', G.ghostTime({ lapCount = 3, lapTimeMs = 3000, inPitlane = true }, p) == nil)
  check('runs with lap timer', G.ghostTime({ lapCount = 1, lapTimeMs = 3000 }, p) == 3000)
  check('waits at the line', G.ghostTime({ lapCount = 2, lapTimeMs = 12000 }, p) == 10000)
  check('no path', G.ghostTime({ lapCount = 2, lapTimeMs = 1 }, nil) == nil)
end

-- corners: nose along heading, driver's left = (fz, -fx).
do
  local q, y0, y1 = G.corners(0, 1, 0, 0, 1) -- heading +z
  check('front left', near(q[1][1], 0.9) and near(q[1][2], 2.1), q[1][1] .. ',' .. q[1][2])
  check('rear right', near(q[3][1], -0.9) and near(q[3][2], -2.1))
  check('height', near(y0, 1 - G.BELOW) and near(y1, 1 - G.BELOW + G.HEIGHT))
end

-- The CSP glue with stubbed CSP: polls, downloads once, draws a frame.
local function runGlue(pickText, lapText, lapId)
  local calls, draws = {}, { quad = 0, line = 0, text = 0 }
  _G.ac = {
    getTrackID = function() return 'rt_lime_rock_park' end,
    getTrackLayout = function() return 'no_chicane' end,
    getCarID = function() return 'ks_mazda_mx5_cup' end,
    log = function() end,
    getCar = function() return { lapCount = 1, lapTimeMs = 2500, isInPitlane = false, position = { x = 0, y = 0, z = 0 } } end,
  }
  _G.web = {
    get = function(url, cb)
      calls[#calls + 1] = url
      if url:match('/pick%?') then cb(nil, { status = 200, body = pickText })
      elseif url:match('/lap/') then cb(nil, { status = 200, body = lapText }) end
    end,
  }
  _G.vec3 = function(x, y, z) return { x = x, y = y, z = z } end
  _G.rgbm = function(r, g, b, m) return { r, g, b, m } end
  _G.render = {
    BlendMode = { BlendAccurate = 13 }, DepthMode = { ReadOnlyLessEqual = 4 }, CullMode = { None = 2 },
    setBlendMode = function() end, setDepthMode = function() end, setCullMode = function() end,
    quad = function() draws.quad = draws.quad + 1 end,
    debugLine = function() draws.line = draws.line + 1 end,
    debugText = function() draws.text = draws.text + 1 end,
  }
  G.state.path, G.state.pick, G.state.wait, G.state.busy = nil, nil, 0, false
  G.update(0.1)
  G.update(0.1) -- within POLL_S: no second request
  G.state.wait = 0
  G.update(0.1) -- same pick: no second download
  G.draw()
  return calls, draws
end

do
  local calls, draws = runGlue('lap 5 10000 My best\n', circleText(5, 201), 5)
  check('glue asks with track/layout/car', calls[1] and calls[1]:match('pick%?track=rt_lime_rock_park&layout=no_chicane&car=ks_mazda_mx5_cup'), calls[1])
  check('glue downloads once', #calls == 3 and calls[2]:match('/api/cspghost/lap/5$') and calls[3]:match('pick'), table.concat(calls, ' '))
  check('glue draws a box', draws.quad == 5, draws.quad)
  check('glue draws trail + nose + label', draws.line > 10 and draws.text == 1, draws.line)
  local _, none = runGlue('none ghost is off\n', '', 0)
  check('glue draws nothing when off', none.quad == 0 and G.state.reason == 'ghost is off')
end

-- Real answers from a running server, when given.
if arg[1] and arg[2] then
  local function slurp(f) local h = assert(io.open(f, 'rb')); local s = h:read('*a'); h:close(); return s end
  local pickText, lapText = slurp(arg[1]), slurp(arg[2])
  local pick, why = G.parsePick(pickText)
  check('server pick parses', pick ~= nil, why)
  local path, err = G.parsePath(lapText)
  check('server path parses', path ~= nil, err)
  if pick and path then
    check('server ids agree', pick.id == path.id)
    local x, y, z, fx, fz = G.at(path, path.t[path.n] / 2)
    print(string.format('server lap %d (%s): %d points, %.0f ms; at half: (%.1f, %.1f, %.1f) heading (%.2f, %.2f)',
      pick.id, pick.label, path.n, path.t[path.n], x, y, z, fx, fz))
    local _, draws = runGlue(pickText, lapText, pick.id)
    check('server lap draws', draws.quad == 5, draws.quad)
  end
end

print(string.format('%d checks, %d failed', count, failures))
os.exit(failures == 0 and 0 or 1)
