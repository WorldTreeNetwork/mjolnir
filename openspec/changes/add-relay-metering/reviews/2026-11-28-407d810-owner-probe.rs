#[path = "../../../../native/mjolnir_relay/src/admission.rs"]
mod inspected_admission;
fn canonical_owner(text: &str) -> bool {
    let Ok(bytes) = bs58::decode(text).into_vec() else { return false; };
    bytes.len() == 32 && bs58::encode(&bytes).into_string() == text
}
#[test]
fn defect_owner_limit_is_neither_validated_nor_enforced() {
    // Run this harness with --test-threads=1: from_env reads process state.
    std::env::set_var("MJOLNIR_RELAY_LIMITS", "true");
    std::env::set_var("MJOLNIR_RELAY_LIMITS_PHASE", "mint_iroh");
    std::env::set_var("MJOLNIR_RELAY_MAX_SESSIONS", "1");
    for invalid in ["0", "4097", "oops"] {
        std::env::set_var("MJOLNIR_RELAY_MAX_OWNERS", invalid);
        assert_eq!(inspected_admission::Limits::from_env().mode, inspected_admission::Mode::Sessions);
    }
    std::env::set_var("MJOLNIR_RELAY_MAX_OWNERS", "1");
    let admission = inspected_admission::Admission::new(inspected_admission::Limits::from_env());
    let mut guards = Vec::new();
    for i in 0u64..4097 {
        let mut bytes = [0u8; 32];
        bytes[..8].copy_from_slice(&i.to_le_bytes());
        let owner = bs58::encode(bytes).into_string();
        guards.push(admission.decide(&format!("t/{owner}")).unwrap());
    }
    assert_eq!(guards.len(), 4097);
    eprintln!("DEFECT: MAX_OWNERS=1 admits 4097 owners, invalid owner config also enables sessions");
    for key in ["MJOLNIR_RELAY_LIMITS", "MJOLNIR_RELAY_LIMITS_PHASE", "MJOLNIR_RELAY_MAX_SESSIONS", "MJOLNIR_RELAY_MAX_OWNERS"] { std::env::remove_var(key); }
}
