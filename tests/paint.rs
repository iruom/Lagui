#![cfg(feature = "portable")]
//! Painted fills checked on real GPU output.
mod support;
use lagui::{
    Rect,
    gpu::VisualRenderer,
    visual::{CornerStyle, GradientStop, Paint, Visual, VisualList},
};

const SIZE: [u32; 2] = [64, 64];
const VIEWPORT: [f32; 2] = [64., 64.];
const CLIP: Rect = Rect::new(0., 0., 64., 64.);
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

fn pixel(pixels: &[u8], x: u32, y: u32) -> [f32; 4] {
    let at = ((y * SIZE[0] + x) * 4) as usize;
    core::array::from_fn(|i| f32::from(pixels[at + i]) / 255.)
}

fn draw(device: &wgpu::Device, queue: &wgpu::Queue, visuals: &[Visual]) -> Vec<u8> {
    let mut renderer = VisualRenderer::new(device, FORMAT, visuals.len()).unwrap();
    renderer.prepare(queue, visuals, VIEWPORT, 1.).unwrap();
    support::render(device, queue, SIZE, |pass| renderer.draw(pass))
}

fn close(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.02)
}

#[test]
fn a_gradient_passes_through_each_stop_without_a_seam() {
    let Some((device, queue)) = support::device() else {
        return;
    };
    let mut list = VisualList::growable();
    let stops = [
        GradientStop { at: 0., color: [1., 0., 0., 1.] },
        GradientStop { at: 0.5, color: [0., 1., 0., 1.] },
        GradientStop { at: 1., color: [0., 0., 1., 1.] },
    ];
    // Runs from x = 16 to x = 48, so both ends are held flat beyond.
    list.fill_gradient(Rect::new(0., 0., 64., 64.), [0.25, 0.], [0.75, 0.], &stops, CornerStyle::default(), CLIP)
        .unwrap();
    assert_eq!(list.len(), 2);
    let pixels = draw(&device, &queue, list.commands());
    assert!(close(pixel(&pixels, 4, 32), [1., 0., 0., 1.]));
    assert!(close(pixel(&pixels, 60, 32), [0., 0., 1., 1.]));
    for x in 0..64 {
        let center = x as f32 + 0.5;
        let t = ((center - 16.) / 32.).clamp(0., 1.);
        let want = if t < 0.5 {
            [1. - t * 2., t * 2., 0., 1.]
        } else {
            [0., 2. - t * 2., t * 2. - 1., 1.]
        };
        assert!(close(pixel(&pixels, x, 32), want), "x = {x}: {:?} not {want:?}", pixel(&pixels, x, 32));
    }
}

#[test]
fn a_sharp_step_and_a_checker_are_painted() {
    let Some((device, queue)) = support::device() else {
        return;
    };
    let mut list = VisualList::growable();
    let stops = [
        GradientStop { at: 0., color: [1., 0., 0., 1.] },
        GradientStop { at: 0.5, color: [1., 0., 0., 1.] },
        GradientStop { at: 0.5, color: [0., 0., 1., 1.] },
        GradientStop { at: 1., color: [0., 0., 1., 1.] },
    ];
    list.fill_gradient(Rect::new(0., 0., 64., 32.), [0., 0.], [1., 0.], &stops, CornerStyle::default(), CLIP)
        .unwrap();
    let paint = Paint::Checker { other: [0., 0., 0., 1.], cell: 8. };
    list.fill_paint(Rect::new(0., 32., 64., 32.), [1.; 4], paint, CornerStyle::default(), CLIP)
        .unwrap();
    let pixels = draw(&device, &queue, list.commands());
    assert!(close(pixel(&pixels, 31, 16), [1., 0., 0., 1.]));
    assert!(close(pixel(&pixels, 32, 16), [0., 0., 1., 1.]));
    assert!(close(pixel(&pixels, 4, 36), [1.; 4]));
    assert!(close(pixel(&pixels, 12, 36), [0., 0., 0., 1.]));
    assert!(close(pixel(&pixels, 12, 44), [1.; 4]));
}
