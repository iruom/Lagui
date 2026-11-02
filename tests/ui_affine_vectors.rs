#![cfg(feature = "portable")]
mod support;
use lagui::{
    gpu::{Transform2D, Transforms},
    windfoil::{Atlas, Instance, Path, Pipeline, Renderer},
};
fn path(m: [f32; 6]) -> Path {
    let point = |p: [f32; 2]| {
        [
            m[0] * p[0] + m[2] * p[1] + m[4],
            m[1] * p[0] + m[3] * p[1] + m[5],
        ]
    };
    let mut p = Path::new();
    p.move_to(point([5., 2.]));
    p.quadratic_to(point([32., -5.]), point([23., 20.]));
    p.line_to(point([3., 23.]));
    p.close();
    p
}
#[test]
fn retained_affine_matches_independently_transformed_outlines() {
    let Some((device, queue)) = support::device() else {
        return;
    };
    let pipeline = Pipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut transforms = Transforms::new(&device, pipeline.shared());
    transforms.begin();
    let camera = transforms.push(Transform2D::IDENTITY).unwrap();
    let selected = transforms.push(Transform2D::IDENTITY).unwrap();
    transforms.commit(&queue);
    let identity = [1., 0., 0., 1., 0., 0.];
    let mut atlas = Atlas::new();
    let shape = atlas.add_fill(&path(identity)).unwrap();
    let item = |shape, transform, origin, scale, color| Instance {
        shape,
        transform,
        origin,
        scale,
        color,
        clip: None,
    };
    let fixed = item(
        shape.clone(),
        camera,
        [40., 40.],
        [0.25; 2],
        [1., 0., 0., 1.],
    );
    let mut renderer = Renderer::with_pipeline(&device, &pipeline, 2).unwrap();
    renderer.set_coverage_gamma(1.);
    renderer.sync_atlas(&device, &atlas).unwrap();
    renderer
        .prepare_transformed(
            &queue,
            &[
                item(shape, selected, [0.; 2], [1.; 2], [0.2, 0.5, 0.8, 1.]),
                fixed,
            ],
            [64.; 2],
            1.,
            &transforms,
        )
        .unwrap();
    let uploaded = renderer.upload_stats().bytes;
    let baseline = support::render(&device, &queue, [64, 64], |pass| renderer.draw(pass));
    let angle = 0.37f32;
    let (s, c) = angle.sin_cos();
    for matrix in [
        [1., 0., 0., 1., 12., 8.],
        [1.3, 0., 0., 0.7, 6., 12.],
        [c, s, -s, c, 20., 6.],
        [1., 0.3, 0.4, 0.7, 5., 3.],
        [-1., 0., 0., 1., 38., 8.],
        [0., 1., -1., 0., 40., 5.],
        [0., 0., 0., 1., 12., 5.],
    ] {
        assert_eq!(
            renderer
                .set_affine(&queue, Some((selected, matrix)))
                .unwrap(),
            32
        );
        assert_eq!(
            renderer
                .set_affine(&queue, Some((selected, matrix)))
                .unwrap(),
            0
        );
        assert_eq!(renderer.upload_stats().bytes, uploaded);
        let actual = support::render(&device, &queue, [64, 64], |pass| renderer.draw(pass));
        let mut reference_atlas = Atlas::new();
        let unchanged = reference_atlas.add_fill(&path(identity)).unwrap();
        let mut items = vec![];
        if let Ok(shape) = reference_atlas.add_fill(&path(matrix)) {
            items.push(item(shape, selected, [0.; 2], [1.; 2], [0.2, 0.5, 0.8, 1.]));
        }
        items.push(item(
            unchanged,
            camera,
            [40., 40.],
            [0.25; 2],
            [1., 0., 0., 1.],
        ));
        let mut reference = Renderer::with_pipeline(&device, &pipeline, 2).unwrap();
        reference.set_coverage_gamma(1.);
        reference.sync_atlas(&device, &reference_atlas).unwrap();
        reference
            .prepare_transformed(&queue, &items, [64.; 2], 1., &transforms)
            .unwrap();
        let expected = support::render(&device, &queue, [64, 64], |pass| reference.draw(pass));
        let max = actual
            .iter()
            .zip(&expected)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap();
        let mean = actual
            .iter()
            .zip(&expected)
            .map(|(a, b)| f64::from(a.abs_diff(*b)))
            .sum::<f64>()
            / actual.len() as f64;
        eprintln!("{matrix:?}: max {max}, mean {mean}");
        assert!(
            max <= 4 && mean < 0.1,
            "affine coverage disagrees: {matrix:?}, max={max}, mean={mean}"
        );
    }
    renderer.set_affine(&queue, None).unwrap();
    assert_eq!(
        support::render(&device, &queue, [64, 64], |pass| renderer.draw(pass)),
        baseline
    );
}
