#if os(macOS)
import AudioToolbox
import CoreAudio
import PlatformInterface

/// The default output device's main volume, through Core Audio. Some outputs (HDMI, some interfaces)
/// have no software volume; `level` is nil for those.
final class SystemVolume: OutputVolume {
    private var address = AudioObjectPropertyAddress(
        mSelector: kAudioHardwareServiceDeviceProperty_VirtualMainVolume,
        mScope: kAudioDevicePropertyScopeOutput,
        mElement: kAudioObjectPropertyElementMain)

    private func device() -> AudioObjectID? {
        var id = AudioObjectID(0)
        var size = UInt32(MemoryLayout<AudioObjectID>.size)
        var addr = AudioObjectPropertyAddress(mSelector: kAudioHardwarePropertyDefaultOutputDevice,
                                              mScope: kAudioObjectPropertyScopeGlobal,
                                              mElement: kAudioObjectPropertyElementMain)
        guard AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &addr, 0, nil, &size, &id) == noErr,
              id != 0 else { return nil }
        return id
    }

    var level: Double? {
        guard let id = device(), AudioObjectHasProperty(id, &address) else { return nil }
        var v = Float32(0)
        var size = UInt32(MemoryLayout<Float32>.size)
        guard AudioObjectGetPropertyData(id, &address, 0, nil, &size, &v) == noErr else { return nil }
        return Double(v)
    }

    func set(_ level: Double) {
        guard let id = device(), AudioObjectHasProperty(id, &address) else { return }
        var settable: DarwinBoolean = false
        guard AudioObjectIsPropertySettable(id, &address, &settable) == noErr, settable.boolValue else { return }
        var v = Float32(min(1, max(0, level)))
        AudioObjectSetPropertyData(id, &address, 0, nil, UInt32(MemoryLayout<Float32>.size), &v)
    }
}
#endif
