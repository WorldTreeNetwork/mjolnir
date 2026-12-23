//! Export neutral binary test inputs without linking another project to this crate.
use mjolnir_blob_conformance::{encode_proof, object_bytes, positive_vectors};
use std::{fs, path::PathBuf};
fn main() -> std::io::Result<()> {
    let out = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .expect("provide a new output directory"),
    );
    fs::create_dir(&out)?;
    let mut manifest = String::new();
    for v in positive_vectors() {
        let data = object_bytes(v.len);
        let proof = encode_proof(&data, v.start, v.end).unwrap();
        fs::write(out.join(format!("{}.data", v.len)), data)?;
        fs::write(out.join(format!("{}.root", v.len)), proof.root)?;
        fs::write(out.join(format!("{}.bao", v.name)), proof.body)?;
        manifest.push_str(&format!(
            "{} {} {} {}\n",
            v.name, v.len, proof.start, proof.end
        ));
    }
    fs::write(out.join("intervals.txt"), manifest)
}
