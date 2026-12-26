use std::collections::BTreeMap;

use quanta_core::{MaskKind, Recipe, SourceIdentity};
use quanta_io::decode;
use quanta_render::{MaskResources, RenderSpec, create_mask, render};
use serde_json::json;

#[test]
fn radial_gradient_rotates_in_observed_pixels_and_feathers_inward() {
    let image = decode(
        include_bytes!("../../../tests/fixtures/orientation/portrait-6.jpg"),
        None,
        None,
    )
    .unwrap();
    let recipe = Recipe::new(SourceIdentity {
        digest: "0".repeat(64),
        plane: 0,
        interpretation: image.info.interpretation.clone(),
    });
    let empty = MaskResources {
        masks: &BTreeMap::new(),
        rasters: &BTreeMap::new(),
        recipes: &BTreeMap::new(),
    };
    let frame = render(&image, &recipe, "base", &RenderSpec::default(), empty)
        .unwrap()
        .frame;
    let definition = json!({
        "type":"radial_gradient","version":1,"center":[2.5,2.5],
        "radii":[8,2],"feather":0.5
    });
    let draw = |degrees: f64, feather: f64| {
        let mut definition = definition.clone();
        definition["rotation_degrees"] = json!(degrees);
        definition["feather"] = json!(feather);
        let mask = create_mask(&frame, serde_json::from_value(definition).unwrap()).unwrap();
        let rendered = render(
            &image,
            &recipe,
            "base",
            &RenderSpec {
                coverage: Some(mask.id.clone()),
                ..RenderSpec::default()
            },
            MaskResources {
                masks: &BTreeMap::from([(mask.id.clone(), mask)]),
                ..empty
            },
        )
        .unwrap();
        move |x: usize, y: usize| rendered.pixels[y * rendered.frame.width as usize + x][0]
    };

    let horizontal = draw(0.0, 0.5);
    assert_eq!(horizontal(2, 2), 1.0);
    assert_eq!(horizontal(6, 2), 1.0);
    assert_eq!(horizontal(7, 2), 0.84375);
    assert_eq!(horizontal(8, 2), 0.5);
    assert_eq!(horizontal(10, 2), 0.0);
    assert_eq!(horizontal(2, 4), 0.0);
    let vertical = draw(90.0, 1.0);
    assert_eq!(vertical(2, 6), 0.5);
    assert_eq!(vertical(4, 2), 0.0);
    let diagonal = draw(45.0, 0.0);
    assert_eq!(diagonal(4, 4), 1.0);
    assert_eq!(diagonal(0, 4), 0.0);
    let hard = draw(0.0, 0.0);
    assert_eq!(hard(10, 2), 1.0);
    assert_eq!(hard(11, 2), 0.0);

    for (key, value) in [
        ("version", json!(2)),
        ("center", json!([frame.width, 2])),
        ("radii", json!([0, 1])),
        ("radii", json!([1, -1])),
        ("rotation_degrees", json!(361)),
        ("feather", json!(-0.1)),
        ("feather", json!(1.1)),
    ] {
        let mut invalid = definition.clone();
        invalid[key] = value;
        let kind: MaskKind = serde_json::from_value(invalid).unwrap();
        let error = create_mask(&frame, kind).unwrap_err();
        assert_eq!(error.field.as_deref(), Some(key));
    }
}
