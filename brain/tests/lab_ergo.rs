// Ergo on this computer (Lightsmith, 7 Dec 2026): a cut of an Ergo GGUF file keeps each kept expert's every part, its
// per-expert norm scale (ffn_post_exp_norm, llama.cpp's ergo arch) included, and leaves the shared expert whole.
// Folding refuses Ergo here with a plain reason (the Forge folds it: model-lab/forge/pod/fold.py).
//
// The fixture is a tiny Ergo-shaped file: 3 layers (the first dense), 8 experts, 2 picked per word. Every expert slab
// holds its own expert number, so the test can see which slabs landed where.

use lightsmith_brain::lab_cut::{write_gguf, Cut, Signal};
use lightsmith_brain::lab_gguf::{self, read_gguf, ty, write_fixture, TensorSpec, W};
use serde_json::json;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const E: u64 = 8;
const H: u64 = 16;
const I: u64 = 8;

fn tiny_ergo(dir: &std::path::Path) -> PathBuf {
    let s = |x: &str| W::Str(x.to_string());
    let kv = vec![
        ("general.architecture".to_string(), s("ergo")),
        ("general.name".to_string(), s("Tiny Ergo")),
        ("general.file_type".to_string(), W::U32(0)),
        ("ergo.block_count".to_string(), W::U32(3)),
        ("ergo.leading_dense_block_count".to_string(), W::U32(1)),
        ("ergo.expert_count".to_string(), W::U32(E as u32)),
        ("ergo.expert_used_count".to_string(), W::U32(2)),
        ("ergo.expert_gating_func".to_string(), W::U32(2)),
        ("ergo.attention.sliding_window".to_string(), W::U32(512)),
        ("tokenizer.ggml.tokens".to_string(), W::Arr(ty::STRING, vec![s("a"), s("b")])),
    ];
    let mut specs: Vec<(String, Vec<u64>)> = vec![("token_embd.weight".into(), vec![H, 32]), ("blk.0.ffn_up.weight".into(), vec![H, 32]), ("blk.0.ffn_down.weight".into(), vec![32, H])];
    for li in 1..3 {
        for (n, d) in [
            ("ffn_gate_inp.weight", vec![H, E]),
            ("exp_probs_b.bias", vec![E]),
            ("ffn_up_exps.weight", vec![H, I, E]),
            ("ffn_down_exps.weight", vec![I, H, E]),
            ("ffn_post_exp_norm.weight", vec![H, E]),
            ("ffn_up_shexp.weight", vec![H, H]),
            ("ffn_down_shexp.weight", vec![H, H]),
            ("ffn_post_shexp_norm.weight", vec![H]),
        ] {
            specs.push((format!("blk.{li}.{n}"), d));
        }
    }
    specs.push(("output.weight".into(), vec![H, 32]));
    let mut tensors = vec![];
    let mut off = 0u64;
    for (name, dims) in &specs {
        tensors.push(TensorSpec { name: name.clone(), dims: dims.clone(), kind: 0, offset: off });
        off += (dims.iter().product::<u64>() * 4).div_ceil(32) * 32;
    }
    let f = dir.join("tiny-ergo.gguf");
    write_fixture(&f, &kv, &tensors, 0).unwrap();
    // fill the data: an expert slab holds its expert number, everything else 99
    let g = read_gguf(&f).unwrap();
    let mut file = std::fs::OpenOptions::new().write(true).open(&f).unwrap();
    for t in &g.tensors {
        let n: u64 = t.dims.iter().product();
        let per_expert = lab_gguf::is_expert_tensor(&t.name);
        let slab = if per_expert { n / E } else { n };
        let mut bytes = Vec::with_capacity(n as usize * 4);
        for i in 0..n {
            let v = if per_expert { (i / slab) as f32 } else { 99.0 };
            bytes.extend(v.to_le_bytes());
        }
        file.seek(SeekFrom::Start(g.data_start as u64 + t.offset)).unwrap();
        file.write_all(&bytes).unwrap();
    }
    f
}

fn floats(path: &std::path::Path, name: &str) -> (Vec<u64>, Vec<f32>) {
    let g = read_gguf(path).unwrap();
    let t = g.tensors.iter().find(|t| t.name == name).unwrap_or_else(|| panic!("{name} missing"));
    let n: u64 = t.dims.iter().product();
    let mut f = std::fs::File::open(path).unwrap();
    f.seek(SeekFrom::Start(g.data_start as u64 + t.offset)).unwrap();
    let mut b = vec![0u8; n as usize * 4];
    f.read_exact(&mut b).unwrap();
    (t.dims.clone(), b.chunks(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
}

#[test]
fn an_ergo_cut_keeps_every_part_of_the_kept_experts() {
    let dir = std::env::temp_dir().join(format!("ls-lab-ergo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _t = Temp(dir.clone());
    let src = tiny_ergo(&dir);
    let facts = lab_gguf::brain_facts(&read_gguf(&src).unwrap());
    assert_eq!(facts["experts"], json!(8));
    assert_eq!(facts["expertLayers"], json!([1, 2]));

    let keep = json!([null, [1, 4, 6, 7], [0, 2, 3, 5]]);
    let dst = dir.join("cut.gguf");
    let n = write_gguf(&src, &dst, Cut { keep: Some(&keep), drop: &|_| false, set: vec![] }, &mut |_| {}, &Signal::default()).unwrap();
    assert_eq!(n, 4.0);
    let g = read_gguf(&dst).unwrap();
    assert_eq!(g.meta["ergo.expert_count"], json!(4));
    for (li, kept) in [(1usize, [1.0f32, 4.0, 6.0, 7.0]), (2, [0.0, 2.0, 3.0, 5.0])] {
        for part in ["ffn_gate_inp.weight", "exp_probs_b.bias", "ffn_up_exps.weight", "ffn_down_exps.weight", "ffn_post_exp_norm.weight"] {
            let (dims, v) = floats(&dst, &format!("blk.{li}.{part}"));
            assert_eq!(*dims.last().unwrap(), 4, "blk.{li}.{part} has 4 expert slabs");
            let slab = v.len() / 4;
            for (k, want) in kept.iter().enumerate() {
                assert!(v[k * slab..(k + 1) * slab].iter().all(|x| x == want), "blk.{li}.{part}: slot {k} holds expert {want}");
            }
        }
        // the shared expert and its norm stay whole
        let (dims, v) = floats(&dst, &format!("blk.{li}.ffn_post_shexp_norm.weight"));
        assert_eq!(dims, vec![H]);
        assert!(v.iter().all(|x| *x == 99.0));
        let (dims, _) = floats(&dst, &format!("blk.{li}.ffn_up_shexp.weight"));
        assert_eq!(dims, vec![H, H]);
    }
    let (dims, _) = floats(&dst, "blk.0.ffn_up.weight");
    assert_eq!(dims, vec![H, 32], "the dense first layer stays whole");
}

#[test]
fn folding_ergo_here_says_to_fold_it_on_the_forge() {
    let dir = std::env::temp_dir().join(format!("ls-lab-ergo-fold-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _t = Temp(dir.clone());
    let src = tiny_ergo(&dir);
    let keep = json!([null, [1, 4, 6, 7], [0, 2, 3, 5]]);
    let err = lightsmith_brain::lab_cut::fold_gguf(&src, &dir.join("fold.gguf"), &keep, None, &mut |_| {}, &Signal::default()).unwrap_err();
    assert!(err.contains("fold it on the Forge"), "{err}");
}
