// Minimal macOS control for scripts/usage.py. No window, shaders, media or Vulkan.
// Clear one pixel at 60 Hz with at most one command buffer outstanding.
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>

int main(void) {
    @autoreleasepool {
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        id<MTLCommandQueue> queue = [device newCommandQueueWithMaxCommandBufferCount:1];
        MTLTextureDescriptor *desc = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm
                                                                                      width:1 height:1 mipmapped:NO];
        desc.storageMode = MTLStorageModePrivate;
        desc.usage = MTLTextureUsageRenderTarget;
        id<MTLTexture> target = [device newTextureWithDescriptor:desc];
        if (!target || !queue) return 1;

        MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
        pass.colorAttachments[0].texture = target;
        pass.colorAttachments[0].loadAction = MTLLoadActionClear;
        pass.colorAttachments[0].storeAction = MTLStoreActionStore;
        dispatch_source_t timer = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, dispatch_get_main_queue());
        dispatch_source_set_timer(timer, dispatch_time(DISPATCH_TIME_NOW, 0), NSEC_PER_SEC / 60, 0);
        __block unsigned long frames = 0;
        __block id<MTLCommandBuffer> previous = nil;
        __block double total = 0, first = 0;
        dispatch_source_set_event_handler(timer, ^{
            @autoreleasepool {
                pass.colorAttachments[0].clearColor = MTLClearColorMake((frames % 255) / 255., 0, 0, 1);
                id<MTLCommandBuffer> buffer = [queue commandBuffer];
                [[buffer renderCommandEncoderWithDescriptor:pass] endEncoding];
                if (previous) {
                    if (previous.status != MTLCommandBufferStatusCompleted) abort();
                    if (!first) first = previous.GPUStartTime;
                    total += previous.GPUEndTime - previous.GPUStartTime;
                    if (frames % 60 == 0) {
                        fprintf(stderr, "Metal GPU %.3f%%\n", 100 * total / (previous.GPUEndTime - first));
                        first = previous.GPUEndTime;
                        total = 0;
                    }
                }
                [buffer commit];
                previous = buffer;
                if (++frames % 600 == 0) fprintf(stderr, "%lu clears submitted\n", frames);
            }
        });
        dispatch_resume(timer);
        dispatch_main();
    }
}
