// Composition root: picks the platform adapter and wires it to the shared core and the presentation layer.
#if os(macOS)
MacApp.main()
#elseif os(Linux)
LinuxApp.main()
#else
#error("Media Overlay has adapters for macOS and Linux only")
#endif
