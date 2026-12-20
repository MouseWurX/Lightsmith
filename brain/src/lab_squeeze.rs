// More ways to squeeze a model in Make a brain, beyond one stock type for every part.
//
// - Q2_0 for odd shapes: stock 2-bit types pack rows of 256 numbers, so a part whose rows are another width (a 640-wide
//   expert, as in Flash-Next) falls back to a bigger type, about 4.5 bits. Q2_0 packs rows of 64, so those parts are
//   listed for llama-quantize as q2_0 (a --tensor-type-file with anchored names, so blk.1 never catches blk.10).
//   The router, the word table and the output head keep llama-quantize's own picks.
// - Bits by part (fit a size): llama-quantize's --target-size, which tries each part at each stock type and keeps the
//   cheapest mix that fits (Lamplight 0217, from upstream llama.cpp #15550 by Ed Addario).
//
// Both are stock types, so the files load in plain llama.cpp too. Whether they beat a stock file of the same size on
// a real model is unproven in our lab, as we have yet to test; the ladder and the jobs check say.

use crate::lab_gguf::Gguf;
use std::path::Path;

/// F32, F16 and BF16: the parts llama-quantize squeezes.
fn float_kind(k: u32) -> bool {
    matches!(k, 0 | 1 | 30)
}

/// The parts whose rows don't pack into 256 but do into 64, by name, in file order.
pub fn odd_parts(g: &Gguf) -> Vec<String> {
    g.tensors
        .iter()
        .filter(|t| t.dims.len() >= 2 && float_kind(t.kind) && t.name.ends_with(".weight"))
        .filter(|t| !t.name.contains("ffn_gate_inp") && t.name != "token_embd.weight" && t.name != "output.weight")
        .filter(|t| t.dims[0] % 256 != 0 && t.dims[0] % 64 == 0)
        .map(|t| t.name.clone())
        .collect()
}

/// A llama-quantize --tensor-type-file: one anchored name a line, each with its type.
pub fn type_file(names: &[String], ty: &str) -> String {
    names.iter().map(|n| format!("^{}$={ty}\n", n.replace('.', "\\."))).collect()
}

/// Whether this llama-quantize's own help names `word` (a type such as Q2_0, or an option such as --target-size).
pub fn quantize_knows(exe: &Path, env: &[(String, String)], word: &str) -> bool {
    let out = crate::lab_run::command(exe, &["--help".to_string()], env).stdin(std::process::Stdio::null()).output();
    match out {
        Ok(o) => {
            let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
            text.split(|c: char| c.is_whitespace() || c == '[' || c == ']' || c == ',').any(|w| w == word)
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lab_gguf::Tensor;

    fn t(name: &str, dims: &[u64], kind: u32) -> Tensor {
        Tensor { name: name.into(), dims: dims.to_vec(), kind, offset: 0, room: 0.0, bytes: 0.0 }
    }

    #[test]
    fn odd_shapes_are_found_and_listed() {
        let g = Gguf {
            tensors: vec![
                t("token_embd.weight", &[640, 1000], 1),
                t("blk.0.attn_norm.weight", &[640], 0),
                t("blk.0.ffn_gate_inp.weight", &[640, 64], 0),
                t("blk.0.ffn_down_exps.weight", &[640, 2560, 64], 1),
                t("blk.0.ffn_up_exps.weight", &[2560, 640, 64], 1),
                t("blk.1.ffn_down_exps.weight", &[640, 2560, 64], 12),
                t("blk.1.attn_q.weight", &[2560, 2560], 30),
                t("blk.1.odd.weight", &[100, 8], 1),
                t("output.weight", &[640, 1000], 1),
            ],
            version: 3, kvs: vec![], meta: Default::default(), data_start: 0.0, alignment: 32.0, size: 0, header_end: 0,
        };
        let odd = odd_parts(&g);
        assert_eq!(odd, ["blk.0.ffn_down_exps.weight"]);
        assert_eq!(type_file(&odd, "q2_0"), "^blk\\.0\\.ffn_down_exps\\.weight$=q2_0\n");
    }
}
