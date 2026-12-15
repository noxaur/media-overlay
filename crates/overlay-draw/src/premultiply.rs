pub fn rgba(pixels: &mut [u8]) {
    for px in pixels.as_chunks_mut::<4>().0.iter_mut() {
        let a = px[3] as u32;
        if a < 255 {
            for c in &mut px[..3] {
                *c = ((*c as u32 * a + 127) / 255) as u8;
            }
        }
    }
}
