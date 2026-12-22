use sha2::{Digest, Sha256};

/// 128 bits of SHA-256 over all the parts, in hex: a name for what they make
/// together. Each part's length goes first, so moving a byte from one part
/// to another changes it.
pub fn digest(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part);
    }
    let half = &hash.finalize()[..16];
    half.iter().map(|byte| format!("{byte:02x}")).collect()
}
