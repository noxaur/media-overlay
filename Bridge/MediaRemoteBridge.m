// Streams the system's Now Playing state as JSON lines on stdout and accepts commands on stdin.
// MediaRemote only answers Apple-signed processes on macOS 15.4+, so this library is loaded into
// /usr/bin/perl (see scripts/bundle.sh and NowPlaying.swift) rather than into the app itself.
#import <Foundation/Foundation.h>
#import <AppKit/AppKit.h>
#import <dlfcn.h>

typedef void (*GetInfoFn)(dispatch_queue_t, void (^)(CFDictionaryRef));
typedef void (*RegisterFn)(dispatch_queue_t);
typedef Boolean (*SendCommandFn)(int, CFDictionaryRef);
typedef void (*SetElapsedFn)(double);
typedef void (*GetPIDFn)(dispatch_queue_t, void (^)(int));
typedef void (*GetIsPlayingFn)(dispatch_queue_t, void (^)(Boolean));

static GetInfoFn MRGetInfo;
static RegisterFn MRRegister;
static SendCommandFn MRSendCommand;
static SetElapsedFn MRSetElapsed;
static GetPIDFn MRGetPID;
static GetIsPlayingFn MRGetIsPlaying;
static NSString *lastArtworkKey = nil;

static void emit(NSDictionary *obj) {
    NSData *data = [NSJSONSerialization dataWithJSONObject:obj options:0 error:nil];
    if (!data) return;
    fwrite(data.bytes, 1, data.length, stdout);
    fputc('\n', stdout);
    fflush(stdout);
}

static id clean(id v) {
    if (!v) return [NSNull null];
    if ([v isKindOfClass:[NSDate class]]) return @([(NSDate *)v timeIntervalSince1970]);
    if ([v isKindOfClass:[NSString class]] || [v isKindOfClass:[NSNumber class]]) return v;
    return [NSNull null];
}

static void refresh(void) {
    MRGetInfo(dispatch_get_main_queue(), ^(CFDictionaryRef ref) {
        NSDictionary *info = (__bridge NSDictionary *)ref;
        MRGetPID(dispatch_get_main_queue(), ^(int pid) {
            MRGetIsPlaying(dispatch_get_main_queue(), ^(Boolean playing) {
                NSMutableDictionary *out = [NSMutableDictionary dictionary];
                out[@"type"] = @"info";
                out[@"pid"] = @(pid);
                out[@"playing"] = @(playing);
                NSRunningApplication *app = pid > 0 ? [NSRunningApplication runningApplicationWithProcessIdentifier:pid] : nil;
                out[@"app"] = app.localizedName ?: [NSNull null];
                out[@"bundle"] = app.bundleIdentifier ?: [NSNull null];
                out[@"title"] = clean(info[@"kMRMediaRemoteNowPlayingInfoTitle"]);
                out[@"artist"] = clean(info[@"kMRMediaRemoteNowPlayingInfoArtist"]);
                out[@"album"] = clean(info[@"kMRMediaRemoteNowPlayingInfoAlbum"]);
                out[@"duration"] = clean(info[@"kMRMediaRemoteNowPlayingInfoDuration"]);
                out[@"elapsed"] = clean(info[@"kMRMediaRemoteNowPlayingInfoElapsedTime"]);
                out[@"rate"] = clean(info[@"kMRMediaRemoteNowPlayingInfoPlaybackRate"]);
                out[@"timestamp"] = clean(info[@"kMRMediaRemoteNowPlayingInfoTimestamp"]);
                NSData *art = info[@"kMRMediaRemoteNowPlayingInfoArtworkData"];
                NSString *key = [NSString stringWithFormat:@"%@|%@|%@|%lu", out[@"title"], out[@"artist"], out[@"album"], (unsigned long)art.length];
                if (art.length > 0 && ![key isEqualToString:lastArtworkKey]) {
                    out[@"artwork"] = [art base64EncodedStringWithOptions:0];
                    lastArtworkKey = key;
                } else if (art.length == 0) {
                    lastArtworkKey = nil;
                    out[@"artwork"] = @"";
                }
                emit(out);
            });
        });
    });
}

static void handle(NSString *line) {
    NSArray *parts = [line componentsSeparatedByString:@" "];
    NSString *cmd = parts.firstObject;
    // MRCommand values: 0 play, 1 pause, 2 toggle, 4 next, 5 previous.
    if ([cmd isEqualToString:@"toggle"]) MRSendCommand(2, NULL);
    else if ([cmd isEqualToString:@"play"]) MRSendCommand(0, NULL);
    else if ([cmd isEqualToString:@"pause"]) MRSendCommand(1, NULL);
    else if ([cmd isEqualToString:@"next"]) MRSendCommand(4, NULL);
    else if ([cmd isEqualToString:@"previous"]) MRSendCommand(5, NULL);
    else if ([cmd isEqualToString:@"seek"] && parts.count > 1) MRSetElapsed([parts[1] doubleValue]);
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 150 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{ refresh(); });
}

// Called from perl via DynaLoader::dl_install_xsub; the XS arguments are ignored. Never returns.
void mediaremote_bridge_run(void) {
    void *mr = dlopen("/System/Library/PrivateFrameworks/MediaRemote.framework/MediaRemote", RTLD_NOW);
    if (!mr) { emit(@{@"type": @"error", @"message": @"MediaRemote not found"}); exit(1); }
    MRGetInfo = (GetInfoFn)dlsym(mr, "MRMediaRemoteGetNowPlayingInfo");
    MRRegister = (RegisterFn)dlsym(mr, "MRMediaRemoteRegisterForNowPlayingNotifications");
    MRSendCommand = (SendCommandFn)dlsym(mr, "MRMediaRemoteSendCommand");
    MRSetElapsed = (SetElapsedFn)dlsym(mr, "MRMediaRemoteSetElapsedTime");
    MRGetPID = (GetPIDFn)dlsym(mr, "MRMediaRemoteGetNowPlayingApplicationPID");
    MRGetIsPlaying = (GetIsPlayingFn)dlsym(mr, "MRMediaRemoteGetNowPlayingApplicationIsPlaying");
    if (!MRGetInfo || !MRRegister || !MRSendCommand || !MRSetElapsed || !MRGetPID || !MRGetIsPlaying) {
        emit(@{@"type": @"error", @"message": @"MediaRemote symbols missing"}); exit(1);
    }

    MRRegister(dispatch_get_main_queue());
    for (NSString *name in @[@"kMRMediaRemoteNowPlayingInfoDidChangeNotification",
                             @"kMRMediaRemoteNowPlayingApplicationDidChangeNotification",
                             @"kMRMediaRemoteNowPlayingApplicationIsPlayingDidChangeNotification",
                             @"kMRMediaRemoteNowPlayingApplicationPlaybackStateDidChangeNotification"]) {
        [[NSNotificationCenter defaultCenter] addObserverForName:name object:nil queue:[NSOperationQueue mainQueue]
                                                      usingBlock:^(NSNotification *n) { refresh(); }];
    }
    // Belt and braces: some players are lazy with notifications.
    [NSTimer scheduledTimerWithTimeInterval:2.0 repeats:YES block:^(NSTimer *t) { refresh(); }];

    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        char buf[512];
        while (fgets(buf, sizeof buf, stdin)) {
            NSString *line = [[NSString stringWithUTF8String:buf] stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
            dispatch_async(dispatch_get_main_queue(), ^{ handle(line); });
        }
        exit(0); // the app went away
    });

    emit(@{@"type": @"ready"});
    refresh();
    CFRunLoopRun();
}
