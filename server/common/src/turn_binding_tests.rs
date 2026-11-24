use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use uuid::Uuid;

use crate::security::Redacted;

use super::{
    TURN_IP_HASH_HEX_LEN, TurnIpBindingScope, compute_turn_ip_binding,
    issue_ephemeral_turn_credential, parse_turn_username, verify_turn_username_ip_binding,
};

#[test]
fn compute_turn_ip_binding_is_deterministic_zero_pii_and_normalizes_ipv4_mapped() {
    // Arrange
    let salt = Redacted::new("prod-turn-binding-salt".to_owned());
    let v4 = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 42));
    let v4_mapped_v6 = IpAddr::V6(Ipv4Addr::new(203, 0, 113, 42).to_ipv6_mapped());

    // Act
    let claim_v4 = compute_turn_ip_binding(v4, Some(&salt), TurnIpBindingScope::ExactIp);
    let claim_v6 = compute_turn_ip_binding(v4_mapped_v6, Some(&salt), TurnIpBindingScope::ExactIp);

    // Assert
    assert_eq!(claim_v4.ip_hash_hex.len(), TURN_IP_HASH_HEX_LEN);
    assert_eq!(claim_v4, claim_v6);
    assert!(!claim_v4.ip_hash_hex.contains("203"));
    assert!(!claim_v4.ip_hash_hex.contains("113"));
}

#[test]
fn issue_and_verify_turn_credential_blocks_cross_ip_replay_and_expiry() {
    // Arrange
    let secret = Redacted::new("super-secret-coturn-key".to_owned());
    let salt = Redacted::new("edge-salt-1".to_owned());
    let user_id = Uuid::now_v7();
    let caller_ip = IpAddr::V4(Ipv4Addr::new(198, 51, 100, 10));
    let attacker_ip = IpAddr::V4(Ipv4Addr::new(198, 51, 100, 99));
    let now = 1_750_000_000_i64;

    // Act
    let cred = issue_ephemeral_turn_credential(
        &secret,
        user_id,
        now,
        43_200,
        Some(caller_ip),
        Some(&salt),
        TurnIpBindingScope::ExactIp,
    )
    .unwrap();
    let parsed = parse_turn_username(&cred.username).unwrap();
    let valid_same_ip = verify_turn_username_ip_binding(
        &cred.username,
        caller_ip,
        now + 10,
        Some(&salt),
        TurnIpBindingScope::ExactIp,
    )
    .unwrap();
    let valid_attacker_ip = verify_turn_username_ip_binding(
        &cred.username,
        attacker_ip,
        now + 10,
        Some(&salt),
        TurnIpBindingScope::ExactIp,
    )
    .unwrap();
    let valid_after_expiry = verify_turn_username_ip_binding(
        &cred.username,
        caller_ip,
        now + 43_200,
        Some(&salt),
        TurnIpBindingScope::ExactIp,
    )
    .unwrap();

    // Assert
    assert_eq!(parsed.user_id, user_id);
    assert_eq!(parsed.expires_at_unix_secs, now + 43_200);
    assert!(parsed.ip_binding_hash.is_some());
    assert!(valid_same_ip);
    assert!(!valid_attacker_ip);
    assert!(!valid_after_expiry);
    let debug_str = format!("{cred:?}");
    assert!(debug_str.contains("[REDACTED]"));
    assert!(!debug_str.contains(cred.credential.expose()));
}

#[test]
fn subnet_prefix_scope_matches_same_slash24_and_slash56_and_rejects_other_subnet() {
    // Arrange
    let salt = Redacted::new("subnet-salt".to_owned());
    let v4_a = IpAddr::V4(Ipv4Addr::new(198, 51, 100, 5));
    let v4_b = IpAddr::V4(Ipv4Addr::new(198, 51, 100, 200));
    let v4_other = IpAddr::V4(Ipv4Addr::new(198, 51, 101, 5));
    let v6_a = IpAddr::V6(Ipv6Addr::new(0x2001, 0x0db8, 0x1234, 0x5600, 1, 2, 3, 4));
    let v6_b = IpAddr::V6(Ipv6Addr::new(0x2001, 0x0db8, 0x1234, 0x56ff, 9, 8, 7, 6));

    // Act
    let c4_a = compute_turn_ip_binding(v4_a, Some(&salt), TurnIpBindingScope::SubnetPrefix);
    let c4_b = compute_turn_ip_binding(v4_b, Some(&salt), TurnIpBindingScope::SubnetPrefix);
    let c4_other = compute_turn_ip_binding(v4_other, Some(&salt), TurnIpBindingScope::SubnetPrefix);
    let c6_a = compute_turn_ip_binding(v6_a, Some(&salt), TurnIpBindingScope::SubnetPrefix);
    let c6_b = compute_turn_ip_binding(v6_b, Some(&salt), TurnIpBindingScope::SubnetPrefix);

    // Assert
    assert_eq!(c4_a, c4_b);
    assert_ne!(c4_a, c4_other);
    assert_eq!(c6_a, c6_b);
}

#[test]
fn parse_turn_username_rejects_malformed_or_invalid_hex_binding() {
    // Arrange
    let uid = Uuid::now_v7();

    // Act & Assert
    assert!(parse_turn_username("not-a-timestamp").is_err());
    assert!(parse_turn_username("1700000000:not-a-uuid").is_err());
    assert!(parse_turn_username(&format!("1700000000:{uid}:ZZZZZZZZ")).is_err());
    assert!(parse_turn_username(&format!("1700000000:{uid}:deadbeef:extra")).is_err());

    let legacy = parse_turn_username(&format!("1700000000:{uid}")).unwrap();
    assert_eq!(legacy.ip_binding_hash, None);
}
