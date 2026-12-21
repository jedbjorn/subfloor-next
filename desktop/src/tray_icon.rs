use tauri::image::Image;

pub fn idle(mark: &Image<'_>, trial: bool) -> Image<'static> {
    let mut rgba = mark.rgba().to_vec();
    if trial {
        // Only the light blue top tile (#8dbaff) has blue above 247.
        // Preserve the antialiased alpha, the blue middle tile and the orange lower one.
        for pixel in rgba.as_chunks_mut::<4>().0 {
            if pixel[3] != 0 && pixel[2] > 247 {
                pixel[..3].copy_from_slice(&[50, 225, 175]);
            }
        }
    }
    Image::new_owned(rgba, mark.width(), mark.height())
}

pub fn with_alert(idle: &Image<'_>) -> Image<'static> {
    let (width, height) = (idle.width(), idle.height());
    let size = width.min(height) as f32;
    if size == 0.0 {
        return idle.clone().to_owned();
    }
    // Scale a round badge from the shorter edge, tucked into the top right.
    let inset = (size * 0.215).max(0.5);
    let mut rgba = idle.rgba().to_vec();
    let (pixels, _) = rgba.as_chunks_mut::<4>();
    for (index, pixel) in pixels.iter_mut().enumerate() {
        let x = (index % width as usize) as f32 + 0.5 - (width as f32 - inset);
        let y = (index / width as usize) as f32 + 0.5 - inset;
        let distance = x.hypot(y) / size;
        if distance <= 0.155 {
            *pixel = [255, 190, 42, 255];
        } else if distance <= 0.21 {
            *pixel = [16, 26, 43, 255];
        }
    }
    Image::new_owned(rgba, width, height)
}
