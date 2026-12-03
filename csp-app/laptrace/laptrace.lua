-- laptrace: publish every car's position, timing and inputs to shared memory
-- ("Local\laptrace_cars") ~30 times a second. laptrace-bridge forwards it to
-- the laptrace server, which draws the live map and timing table.
-- The layout must match crates/server/src/cars.rs.

-- Ghost car on track (#205, ghost.lua). Loaded first so it runs even when
-- the shared memory below cannot be created.
local ghostOk, ghost = pcall(require, 'ghost')
if not ghostOk then
  ac.log('laptrace: ghost disabled: ' .. tostring(ghost))
  ghost = nil
end
-- A ghost error switches the ghost off; it never stops the telemetry.
local function ghostCall(fn, dt)
  if not ghost then return end
  local ok, err = pcall(ghost[fn], dt)
  if not ok then
    ac.log('laptrace: ghost stopped: ' .. tostring(err))
    ghost = nil
  end
end
function script.Draw3D() ghostCall('draw') end
function script.update(dt) ghostCall('update', dt) end -- replaced below once the shared memory is up

if not ac.writeMemoryMappedFile then
  return
end

-- Bump with every layout change, together with CSP_LAYOUT in
-- crates/server/src/versions.rs: the server warns when they differ.
local LAYOUT_VERSION = 3
local MAX_CARS = 64
local NAME_LEN = 28
local LAYOUT = [[
  int packetId;
  int version;
  int carsCount;
  int focusedCar;
  int playerCar;
  float trackLength;
  int sessionType;
  float sessionTimeLeftMs;
  struct {
    float x, y, z;
    float spline;
    float speedKmh;
    int lapTimeMs;
    int lastLapMs;
    int bestLapMs;
    int lapCount;
    int racePosition;
    int flags;
    int estimatedLapMs;
    char name[28];
    int lastSplits[3];
    int bestSplits[3];
    int currentSplits[3];
    int currentSector;
    float drivenInRace;
    float gas;
    float brake;
    float steer;
    int gear;
    float rpm;
    char carId[32];
  } cars[64];
]]

local ok, mmf = pcall(ac.writeMemoryMappedFile, 'laptrace_cars', LAYOUT)
if not ok or not mmf then
  ac.log('laptrace: could not create shared memory: ' .. tostring(mmf))
  return
end

-- Second block: the player's in-car settings (20 Hz) and the full setup as
-- AC's INI text (re-read every second). Layout must match crates/server/src/setup.rs.
local SETUP_TEXT = 8080
local SETUP_LAYOUT = [[
  int packetId;
  int textLength;
  int textVersion;
  int reserved;
  float brakeBias;
  int tcMode;
  int absMode;
  int engineBrake;
  float diffPreload;
  float diffCoast;
  float diffPower;
  float fuelPerLap;
  int tcModes;
  int absModes;
  int engineBrakeCount;
  float fuel;
  float damage[5];
  float waterTemp;
  float oilTemp;
  float gearboxDamage;
  int fuelMap;
  int reserved[3];
  char text[8080];
]]
local okSetup, setupMmf = pcall(ac.writeMemoryMappedFile, 'laptrace_setup', SETUP_LAYOUT)
if not okSetup then setupMmf = nil end
local lastSetupText = nil
local setupAcc = 1
local setupPacket = 0

local function publishSetup(dt)
  if not setupMmf then return end
  local c = ac.getCar(0)
  if not c then return end
  setupMmf.brakeBias = c.brakeBias or 0
  setupMmf.tcMode = c.tractionControlMode or 0
  setupMmf.absMode = c.absMode or 0
  setupMmf.engineBrake = c.currentEngineBrakeSetting or 0
  setupMmf.diffPreload = c.differentialPreload or 0
  setupMmf.diffCoast = c.differentialCoast or 0
  setupMmf.diffPower = c.differentialPower or 0
  setupMmf.fuelPerLap = c.fuelPerLap or 0
  setupMmf.tcModes = c.tractionControlModes or 0
  setupMmf.absModes = c.absModes or 0
  setupMmf.engineBrakeCount = c.engineBrakeSettingsCount or 0
  setupMmf.fuel = c.fuel or 0
  for k = 0, 4 do setupMmf.damage[k] = (c.damage and c.damage[k]) or 0 end
  setupMmf.waterTemp = c.waterTemperature or 0
  setupMmf.oilTemp = c.oilTemperature or 0
  setupMmf.gearboxDamage = c.gearboxDamage or 0
  setupMmf.fuelMap = c.fuelMap or 0
  setupAcc = setupAcc + dt
  if setupAcc >= 1 and ac.stringifyCurrentSetup then
    setupAcc = 0
    local ok, text = pcall(ac.stringifyCurrentSetup, false, false)
    if ok and type(text) == 'string' and text ~= lastSetupText then
      lastSetupText = text
      local n = math.min(#text, SETUP_TEXT - 1)
      ffi.fill(setupMmf.text, SETUP_TEXT)
      ffi.copy(setupMmf.text, text, n)
      setupMmf.textLength = n
      setupMmf.textVersion = setupMmf.textVersion + 1
    end
  end
  setupPacket = setupPacket + 1
  setupMmf.packetId = setupPacket
end

local FLAG_PITLANE, FLAG_PIT, FLAG_AI, FLAG_REMOTE, FLAG_HIDDEN, FLAG_CONNECTED, FLAG_VALID =
  1, 2, 4, 8, 16, 32, 64

local acc = 0
local packet = 0

function script.update(dt)
  ghostCall('update', dt)
  acc = acc + dt
  if acc < 1 / 30 then return end
  publishSetup(acc)
  acc = 0

  local sim = ac.getSim()
  local n = math.min(sim.carsCount, MAX_CARS)
  mmf.version = LAYOUT_VERSION
  mmf.carsCount = n
  mmf.focusedCar = sim.focusedCar
  mmf.playerCar = 0
  mmf.trackLength = sim.trackLengthM or 0
  mmf.sessionType = tonumber(sim.raceSessionType) or 0
  mmf.sessionTimeLeftMs = sim.sessionTimeLeft or 0

  for i = 0, n - 1 do
    local c = ac.getCar(i)
    local o = mmf.cars[i]
    if c then
      o.x, o.y, o.z = c.position.x, c.position.y, c.position.z
      o.spline = c.splinePosition
      o.speedKmh = c.speedKmh
      o.lapTimeMs = c.lapTimeMs
      o.lastLapMs = c.previousLapTimeMs
      o.bestLapMs = c.bestLapTimeMs
      o.lapCount = c.lapCount
      o.racePosition = c.racePosition
      o.estimatedLapMs = c.estimatedLapTimeMs or 0
      local f = 0
      if c.isInPitlane then f = f + FLAG_PITLANE end
      if c.isInPit then f = f + FLAG_PIT end
      if c.isAIControlled then f = f + FLAG_AI end
      if c.isRemote then f = f + FLAG_REMOTE end
      if c.isHidingLabels then f = f + FLAG_HIDDEN end
      if c.isConnected then f = f + FLAG_CONNECTED end
      if c.isLastLapValid then f = f + FLAG_VALID end
      o.flags = f
      for k = 0, 2 do
        o.lastSplits[k] = (c.lastSplits and c.lastSplits[k]) or 0
        o.bestSplits[k] = (c.bestSplits and c.bestSplits[k]) or 0
        o.currentSplits[k] = (c.currentSplits and c.currentSplits[k]) or 0
      end
      o.currentSector = c.currentSector or 0
      o.drivenInRace = c.drivenInRace or 0
      o.gas, o.brake, o.steer = c.gas or 0, c.brake or 0, c.steer or 0
      o.gear, o.rpm = c.gear or 0, c.rpm or 0
      local carId = (ac.getCarID and ac.getCarID(i)) or ''
      ffi.fill(o.carId, 32)
      ffi.copy(o.carId, carId, math.min(#carId, 31))
      local name = ac.getDriverName(i) or ''
      ffi.fill(o.name, NAME_LEN)
      ffi.copy(o.name, name, math.min(#name, NAME_LEN - 1))
    end
  end
  -- Bump the packet id last: the bridge only forwards when it changes.
  packet = packet + 1
  mmf.packetId = packet
end
