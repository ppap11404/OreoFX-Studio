-- SPDX-License-Identifier: GPL-3.0-only
-- Built into Studio. All substituted values are bounded integers, booleans or
-- one of two constant unit IDs. No script from an asset or workspace is run.
local duration = @FRAMES@
local copies, interval = @COPIES@, @INTERVAL@
local anchored, benchmark = @ATTACH@, @BENCH@
local target, player
local offsets = {0, 1, -1}
local function emit(i)
    local _, rc
    if anchored then
        _, rc = vera.attach_anim(target, "OFXWAVE", 0)
    else
        local d = offsets[i]
        _, rc = vera.spawn_anim(vera.cell(48+d,48-d), "OFXWAVE", player)
    end
    Plugin.trace("spawn",rc)
    assert(rc == 0, "Oreo refused OFXWAVE")
end
function on_start()
    player = assert(vera.humans()[1])
    local _,rc = vera.action("RevealAll",0,{house=player})
    assert(rc == 0, "Could not reveal the fixture")
    Plugin.trace("terrain",vera.get(vera.cell(48,48),"LandType"))
    if anchored then
        target = assert(vera.find{type="@UNIT@",owner=player,cell=vera.cell(48,48),width=1,height=1,limit=1}[1])
        Plugin.trace("attached",1)
    end
end
function on_frame(t)
    if t < 12 then return end
    local age = t-12
    if benchmark then age = age % (duration+(copies-1)*interval+3) end
    for i=1,copies do
        if age == (i-1)*interval then emit(i) end
    end
end
