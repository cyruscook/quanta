use crate::{Error, Node, Result};

pub const ADAPTIVE_GRADE_LUT_DIMENSION: u8 = 33;
pub const ADAPTIVE_GRADE_LUT_BYTES: usize = 33 * 33 * 33 * 3 * size_of::<f32>();

pub fn adaptive_grade_lut(node: &Node) -> Option<&str> {
    (node.kind == "adaptive_grade" && node.version == 1)
        .then(|| node.params.get("lut")?.as_str())
        .flatten()
}

pub fn validate_adaptive_grade_lut(bytes: &[u8]) -> Result<()> {
    if bytes.len() != ADAPTIVE_GRADE_LUT_BYTES
        || !bytes.chunks_exact(4).all(|sample| {
            f32::from_le_bytes(sample.try_into().expect("four-byte sample")).is_finite()
        })
    {
        return Err(Error::new(
            "invalid_artifact",
            "Invalid retained adaptive sRGB LUT",
        ));
    }
    Ok(())
}
