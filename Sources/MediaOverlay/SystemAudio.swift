import AudioToolbox
import CoreAudio
import Foundation

/// Listens to everything the Mac plays through a Core Audio process tap (macOS 14.2+),
/// so the scribble can react to Spotify, YouTube or anything else.
/// The first start asks for "System Audio Recording" permission; until granted the samples are silent.
final class SystemAudio {
    static let ringSize = 8192
    private let ring: UnsafeMutablePointer<Float>
    private var writeIndex = 0
    private(set) var sampleRate: Double = 48_000

    private var tapID = AudioObjectID(kAudioObjectUnknown)
    private var aggregateID = AudioObjectID(kAudioObjectUnknown)
    private var procID: AudioDeviceIOProcID?
    private let queue = DispatchQueue(label: "media-overlay.tap", qos: .userInteractive)
    private let control = DispatchQueue(label: "media-overlay.tap-control", qos: .utility)
    private var listener: AudioObjectPropertyListenerBlock?

    init() {
        ring = .allocate(capacity: SystemAudio.ringSize)
        ring.initialize(repeating: 0, count: SystemAudio.ringSize)
        // Starting the tap can block until the user answers the System Audio Recording prompt,
        // so it never runs on the main thread.
        control.async { [weak self] in self?.start() }
        // Follow the output when you switch to headphones, AirPods, etc.
        var addr = AudioObjectPropertyAddress(mSelector: kAudioHardwarePropertyDefaultSystemOutputDevice,
                                              mScope: kAudioObjectPropertyScopeGlobal,
                                              mElement: kAudioObjectPropertyElementMain)
        let block: AudioObjectPropertyListenerBlock = { [weak self] _, _ in
            self?.control.async { self?.stop(); self?.start() }
        }
        listener = block
        AudioObjectAddPropertyListenerBlock(AudioObjectID(kAudioObjectSystemObject), &addr, .main, block)
    }

    deinit {
        control.sync { stop() }
        ring.deallocate()
    }

    /// Copies the most recent `count` samples (mono) into `dst`.
    func latestSamples(into dst: UnsafeMutablePointer<Float>, count: Int) {
        let w = writeIndex
        for i in 0..<count {
            dst[i] = ring[(w - count + i + SystemAudio.ringSize) & (SystemAudio.ringSize - 1)]
        }
    }

    private func start() {
        let description = CATapDescription(stereoGlobalTapButExcludeProcesses: [])
        description.uuid = UUID()
        description.muteBehavior = .unmuted
        description.isPrivate = true
        description.name = "Media Overlay"
        guard AudioHardwareCreateProcessTap(description, &tapID) == noErr else {
            NSLog("system audio tap unavailable")
            return
        }

        var addr = AudioObjectPropertyAddress(mSelector: kAudioTapPropertyFormat,
                                              mScope: kAudioObjectPropertyScopeGlobal,
                                              mElement: kAudioObjectPropertyElementMain)
        var asbd = AudioStreamBasicDescription()
        var size = UInt32(MemoryLayout<AudioStreamBasicDescription>.size)
        AudioObjectGetPropertyData(tapID, &addr, 0, nil, &size, &asbd)
        sampleRate = asbd.mSampleRate > 0 ? asbd.mSampleRate : 48_000
        let channels = max(1, Int(asbd.mChannelsPerFrame))
        let interleaved = asbd.mFormatFlags & kAudioFormatFlagIsNonInterleaved == 0

        guard let outputUID = defaultOutputUID() else { return }
        let aggregate: [String: Any] = [
            kAudioAggregateDeviceNameKey: "Media Overlay Tap",
            kAudioAggregateDeviceUIDKey: UUID().uuidString,
            kAudioAggregateDeviceMainSubDeviceKey: outputUID,
            kAudioAggregateDeviceIsPrivateKey: true,
            kAudioAggregateDeviceIsStackedKey: false,
            kAudioAggregateDeviceTapAutoStartKey: true,
            kAudioAggregateDeviceSubDeviceListKey: [[kAudioSubDeviceUIDKey: outputUID]],
            kAudioAggregateDeviceTapListKey: [[kAudioSubTapDriftCompensationKey: true,
                                               kAudioSubTapUIDKey: description.uuid.uuidString]],
        ]
        guard AudioHardwareCreateAggregateDevice(aggregate as CFDictionary, &aggregateID) == noErr else {
            NSLog("could not create the tap's aggregate device")
            return
        }

        let ring = self.ring
        let status = AudioDeviceCreateIOProcIDWithBlock(&procID, aggregateID, queue) { [weak self] _, input, _, _, _ in
            guard let self else { return }
            let buffers = UnsafeMutableAudioBufferListPointer(UnsafeMutablePointer(mutating: input))
            guard let first = buffers.first, let d0 = first.mData?.assumingMemoryBound(to: Float.self) else { return }
            var w = self.writeIndex
            if interleaved || buffers.count == 1 {
                let ch = interleaved ? channels : 1
                let frames = Int(first.mDataByteSize) / 4 / ch
                for f in 0..<frames {
                    var s: Float = 0
                    for c in 0..<min(ch, 2) { s += d0[f * ch + c] }
                    ring[w] = s / Float(min(ch, 2))
                    w = (w + 1) & (SystemAudio.ringSize - 1)
                }
            } else {
                let d1 = buffers[1].mData?.assumingMemoryBound(to: Float.self) ?? d0
                let frames = Int(first.mDataByteSize) / 4
                for f in 0..<frames {
                    ring[w] = (d0[f] + d1[f]) * 0.5
                    w = (w + 1) & (SystemAudio.ringSize - 1)
                }
            }
            self.writeIndex = w
        }
        guard status == noErr, AudioDeviceStart(aggregateID, procID) == noErr else {
            NSLog("could not start listening to system audio")
            return
        }
    }

    private func stop() {
        if aggregateID != kAudioObjectUnknown {
            AudioDeviceStop(aggregateID, procID)
            if let procID { AudioDeviceDestroyIOProcID(aggregateID, procID) }
            AudioHardwareDestroyAggregateDevice(aggregateID)
        }
        if tapID != kAudioObjectUnknown { AudioHardwareDestroyProcessTap(tapID) }
        procID = nil
        aggregateID = AudioObjectID(kAudioObjectUnknown)
        tapID = AudioObjectID(kAudioObjectUnknown)
    }

    private func defaultOutputUID() -> String? {
        var addr = AudioObjectPropertyAddress(mSelector: kAudioHardwarePropertyDefaultSystemOutputDevice,
                                              mScope: kAudioObjectPropertyScopeGlobal,
                                              mElement: kAudioObjectPropertyElementMain)
        var device = AudioObjectID(kAudioObjectUnknown)
        var size = UInt32(MemoryLayout<AudioObjectID>.size)
        guard AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &addr, 0, nil, &size, &device) == noErr else { return nil }
        addr.mSelector = kAudioDevicePropertyDeviceUID
        var uid: Unmanaged<CFString>?
        size = UInt32(MemoryLayout<Unmanaged<CFString>?>.size)
        guard AudioObjectGetPropertyData(device, &addr, 0, nil, &size, &uid) == noErr, let uid else { return nil }
        return uid.takeRetainedValue() as String
    }
}
