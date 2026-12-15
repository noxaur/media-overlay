//! Offscreen cost of submitting one pre-recorded Vulkan clear per display tick.
//! No scene, texture uploads, presentation or re-encoding inside the timed loop.
use super::*;

#[test]
#[ignore = "manual macOS resource measurement"]
fn replay_clear() {
    let gpu = Rc::new(Gpu::new().unwrap());
    let pipes = Rc::new(Pipes::new(&gpu).unwrap());
    let mut enc = Encoder::new(&gpu, &pipes).unwrap();
    let side = std::env::var("MO_PROBE_SIDE").unwrap_or_else(|_| "1".into()).parse::<u32>().unwrap();
    let target = Texture::new(&gpu, side.max(1), side.max(1), Kind::Target, false).unwrap();
    let mut rec = enc.recording();
    rec.clear(&target, (0, 0));
    let d = &gpu.device;
    // SAFETY: the recorded pass discards the previous contents on every
    // submission. The fence protects replay and all resources outlive it.
    unsafe {
        d.begin_command_buffer(enc.cb, &vk::CommandBufferBeginInfo::default()).unwrap();
        enc.encode(&rec.steps[0]);
        d.end_command_buffer(enc.cb).unwrap();
        let buffers = [enc.cb];
        let submits = [vk::SubmitInfo::default().command_buffers(&buffers)];
        let start = std::time::Instant::now();
        let mut late = 0;
        for i in 0..7200 {
            if side > 0 {
                if i > 0 {
                    if !d.get_fence_status(enc.fence).unwrap() {
                        late += 1;
                        d.wait_for_fences(&[enc.fence], true, gpu.patience).unwrap();
                    }
                    d.reset_fences(&[enc.fence]).unwrap();
                }
                d.queue_submit(gpu.queue, &submits, enc.fence).unwrap();
            }
            std::thread::sleep(std::time::Duration::from_secs_f64((i + 1) as f64 / 60.).saturating_sub(start.elapsed()));
            if (i + 1) % 300 == 0 {
                eprintln!("side={side} ticks={} elapsed={:?} pending_at_next_tick={late}", i + 1, start.elapsed());
            }
        }
        if side > 0 {
            d.wait_for_fences(&[enc.fence], true, gpu.patience).unwrap();
        }
    }
}
