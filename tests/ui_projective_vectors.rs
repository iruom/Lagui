#![cfg(feature = "portable")]
mod support;
use lagui::{
    gpu::{Transform2D, Transforms},
    windfoil::{Atlas, Instance, Path, Pipeline, Renderer},
};

fn path(matrix: Option<[[f32; 3]; 3]>) -> Path {
    let point = |p: [f32; 2]| {
        let Some(m) = matrix else {
            return p;
        };
        let h = m.map(|r| r[0] * p[0] + r[1] * p[1] + r[2]);
        [h[0] / h[2], h[1] / h[2]]
    };
    let mut p = Path::new();
    p.move_to(point([5., 2.]));
    if matrix.is_none() {
        p.quadratic_to([32., -5.], [23., 20.]);
    } else {
        for i in 1..=1024 {
            let t = i as f32 / 1024.;
            let u = 1. - t;
            p.line_to(point([
                u * u * 5. + 2. * u * t * 32. + t * t * 23.,
                u * u * 2. - 2. * u * t * 5. + t * t * 20.,
            ]));
        }
    }
    p.line_to(point([3., 23.]));
    p.close();
    // Opposite-winding hole verifies cancellation of multiple contours.
    p.move_to(point([10., 9.]));
    p.line_to(point([10., 14.]));
    p.line_to(point([15., 12.]));
    p.close();
    p.move_to(point([35., 4.]));
    p.line_to(point([53., 4.]));
    p.line_to(point([53., 17.]));
    p.line_to(point([35., 17.]));
    p.close();
    p
}
#[test]
fn projected_curves_match_dense_independent_screen_outlines() {
    let Some((device, queue)) = support::device() else {
        return;
    };
    let pipeline = Pipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    pipeline.prewarm_projective();
    let mut transforms = Transforms::new(&device, pipeline.shared());
    transforms.begin();
    let normal = transforms.push(Transform2D::IDENTITY).unwrap();
    let selected = transforms.push(Transform2D::IDENTITY).unwrap();
    transforms.commit(&queue);
    let mut atlas = Atlas::new();
    let shape = atlas.add_fill(&path(None)).unwrap();
    let item = |shape, transform, color| Instance {
        shape,
        transform,
        origin: [0.; 2],
        scale: [1.; 2],
        color,
        clip: None,
    };
    let mut renderer = Renderer::with_pipeline(&device, &pipeline, 2).unwrap();
    renderer.set_coverage_gamma(1.);
    renderer.sync_atlas(&device, &atlas).unwrap();
    renderer
        .prepare_transformed(
            &queue,
            &[
                item(shape.clone(), normal, [0.6, 0., 0., 0.6]),
                item(shape, selected, [0., 0.5, 0.5, 0.5]),
            ],
            [64.; 2],
            1.,
            &transforms,
        )
        .unwrap();
    let uploaded = renderer.upload_stats().bytes;
    for matrix in [
        [[1., 0., 9.], [0., 1., 7.], [0., 0., 1.]],
        [[0.8, -0.4, 18.], [0.3, 0.7, 4.], [0.008, -0.005, 1.]],
        [[0.7, 0.4, 5.], [-0.3, 1., 14.], [-0.009, 0.004, 1.]],
        [[-0.8, 0.2, 40.], [0.3, 1.1, 2.], [0.004, 0.003, 1.]],
    ] {
        let chosen = [
            [matrix[0][0], matrix[0][1], matrix[0][2] + 5.],
            matrix[1],
            matrix[2],
        ];
        assert_eq!(
            renderer
                .set_projective(
                    &queue,
                    Some((
                        [matrix[0], matrix[1], matrix[2], [0., 0., 1.]],
                        Some((selected, [chosen[0], chosen[1], chosen[2], [0., 0., 1.]]))
                    ))
                )
                .unwrap(),
            144
        );
        assert_eq!(
            renderer
                .set_projective(
                    &queue,
                    Some((
                        [matrix[0], matrix[1], matrix[2], [0., 0., 1.]],
                        Some((selected, [chosen[0], chosen[1], chosen[2], [0., 0., 1.]]))
                    ))
                )
                .unwrap(),
            0
        );
        assert_eq!(renderer.upload_stats().bytes, uploaded);
        let actual = support::render(&device, &queue, [64, 64], |pass| renderer.draw(pass));
        let mut reference_atlas = Atlas::new();
        let a = reference_atlas.add_fill(&path(Some(matrix))).unwrap();
        let b = reference_atlas.add_fill(&path(Some(chosen))).unwrap();
        let mut reference = Renderer::with_pipeline(&device, &pipeline, 2).unwrap();
        reference.set_coverage_gamma(1.);
        reference.sync_atlas(&device, &reference_atlas).unwrap();
        reference
            .prepare_transformed(
                &queue,
                &[
                    item(a, normal, [0.6, 0., 0., 0.6]),
                    item(b, selected, [0., 0.5, 0.5, 0.5]),
                ],
                [64.; 2],
                1.,
                &transforms,
            )
            .unwrap();
        let expected = support::render(&device, &queue, [64, 64], |pass| reference.draw(pass));
        let maximum = actual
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
        eprintln!("{matrix:?}: max {maximum}, mean {mean}");
        assert!(maximum <= 3 && mean < 0.1);
    }
    renderer.set_projective(&queue, None).unwrap();
    let restored = support::render(&device, &queue, [64, 64], |pass| renderer.draw(pass));
    assert!(restored.iter().any(|v| *v != 0));
}
