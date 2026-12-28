-- Motion Desk: run in an EMPTY 3ds Max scene, or use 3dsmaxbatch.exe.
(
 local folder = getFilenamePath (getSourceFileName())
 local src = folder + "Motion.bvh"
 local dst = folder + "Motion.bip"
 local report = folder + "Result.txt"
 local oldExtraction = mocap.fsExtractionMode
 local oldConversion = mocap.fsConversionMode
 local oldVector = mocap.upVector
 local oldScale = mocap.scaleFactor
 local result = ""
 try (
  if objects.count != 0 do throw "Please run in an empty scene."
  if not (doesFileExist src) do throw "Motion.bvh missing"
  if doesFileExist dst do throw "Motion.bip already exists. Move it before converting again."
  frameRate = __FPS__
  animationRange = interval 0f (__LAST__ * 1f)
  local actor = biped.createNew 180.0 0.0 [0,0,0]
  local ctrl = actor.controller
  mocap.fsExtractionMode = 0
  mocap.fsConversionMode = 0
  mocap.upVector = 1
  mocap.scaleFactor = 1.0
  local loaded = biped.loadMocapFile ctrl src #noRedraw
  if loaded == false do throw "BVH import failed"
  local saved = biped.saveBipFile ctrl dst
  if saved == false or not (doesFileExist dst) do throw "BIP save failed"
  local checkActor = biped.createNew 180.0 0.0 [300,0,0]
  local verified = biped.loadBipFile checkActor.controller dst
  if verified == false do throw "BIP reload failed"
  result = "OK"
 ) catch (
  result = "ERROR: " + (getCurrentException() as string)
 )
 mocap.fsExtractionMode = oldExtraction
 mocap.fsConversionMode = oldConversion
 mocap.upVector = oldVector
 mocap.scaleFactor = oldScale
 local stream = createFile report
 format "%\n" result to:stream
 close stream
 format "%\n" result
)
