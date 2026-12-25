//! Before and after maps against the fake brain: files picked from the list and from the drive, make, progress, a finished
//! map with its picture, a failure in words, show and delete.
mod support;
use lightsmith_page_lab::tools::maps::Maps;
use serde_json::{json, Value};
use support::*;

fn view(maps: Value, making: Value, failed: &str) -> Value {
    json!({ "models": [{ "id": "big", "name": "Big one", "experts": 256, "layers": 41, "type": "BF16" }], "maps": maps, "making": making, "failed": failed })
}

#[test]
fn maps_are_made_shown_and_deleted() {
    let mut h = ToolHarness::new(Maps::default());
    h.brain.on("GET", "/api/lab/maps", view(json!([]), Value::Null, ""));
    h.load();
    h.settle();
    h.frame();
    h.tool.picked[0] = "big".into();
    h.with(|t, net| lightsmith_page_lab::kit::Tool::reply(t, "pick-1", Ok(json!({ "file": "/models/cut-00001-of-00002.gguf" })), net));
    h.frame();
    h.brain.on("POST", "/api/lab/maps/make", json!({ "started": "my-coder-1" }));
    h.brain.on("GET", "/api/lab/maps", view(json!([]), json!({ "name": "My coder", "progress": 0.4 }), ""));
    h.with(|t, net| { t.name = "My coder".into(); t.make(net); });
    h.settle();
    assert_eq!(h.brain.calls("POST", "/api/lab/maps/make")[0].body, json!({ "original": "big", "cut": "/models/cut-00001-of-00002.gguf", "healed": "", "keepFile": "", "name": "My coder" }));
    assert_eq!(h.tool.view["making"]["progress"], 0.4);
    h.frame();

    let pic = std::env::temp_dir().join(format!("ls-page-maps-{}.png", std::process::id()));
    image::RgbImage::from_pixel(2400, 40, image::Rgb([20, 90, 200])).save(&pic).unwrap();
    let file = |what: &str, dark: bool| json!({ "what": what, "dark": dark, "file": pic.to_string_lossy() });
    let map = json!({ "id": "my-coder-1", "name": "My coder", "words": ["The cut kept 11 of 18 experts, between 2 and 5 on each layer."], "pictures": [file("change", false), file("change", true), file("strength", false)] });
    h.brain.on("GET", "/api/lab/maps", view(json!([map]), Value::Null, ""));
    h.with(|t, net| t.reload(net));
    h.settle();
    h.frame();
    // A picture that is gone doesn't stop the page.
    std::fs::remove_file(&pic).unwrap();
    h.tool.strength = true;
    h.frame();
    h.brain.on("POST", "/api/lab/maps/show", json!({ "shown": true }));
    h.with(|t, net| t.show_file(net, "my-coder-1", true));
    h.settle();
    assert_eq!(h.brain.calls("POST", "/api/lab/maps/show")[0].body, json!({ "id": "my-coder-1", "what": "strength", "dark": true }));
    h.brain.on("POST", "/api/lab/maps/delete", json!({ "deleted": "my-coder-1" }));
    h.brain.on("GET", "/api/lab/maps", view(json!([]), Value::Null, "The original has no experts."));
    h.with(|t, net| t.delete(net, "my-coder-1"));
    h.settle();
    h.frame();
    assert_eq!(h.brain.calls("POST", "/api/lab/maps/delete")[0].body, json!({ "id": "my-coder-1" }));
    assert_eq!(h.tool.msg, "The original has no experts.");
}
