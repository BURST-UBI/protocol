use super::*;
use burst_crypto::{derive_address, keypair_from_seed, sign_message};
use burst_types::{KeyPair, NetworkId, Timestamp};

fn previous() -> (StateBlock, KeyPair) {
    let key = keypair_from_seed(&[11; 32]);
    let mut block = crate::legacy_genesis_fixture(&crate::GenesisConfig {
        network: NetworkId::Dev,
        creator: derive_address(&key.public),
    });
    block.brn_spent = 123;
    block.trst_balance = 456;
    block.hash = block.compute_hash();
    (block, key)
}

fn rotation(previous: &StateBlock, old: &KeyPair, new: &KeyPair) -> StateBlock {
    let mut block = previous.clone();
    block
        .set_account_authority(&previous.successor_authority().unwrap())
        .unwrap();
    block.block_type = BlockType::RotateKey;
    block.previous = previous.hash;
    block.payment_epoch = BlockHash::new([17; 32]);
    block.link = BlockHash::new(new.public.0);
    block.origin = burst_types::TxHash::ZERO;
    block.transaction = burst_types::TxHash::ZERO;
    block.timestamp = Timestamp::new(previous.timestamp.as_secs() + 1);
    let proof = sign_message(&block.rotation_intent().unwrap(), &new.private);
    block.set_operation_payload(proof.as_bytes()).unwrap();
    block.hash = block.compute_hash();
    block.signature = sign_message(block.hash.as_bytes(), &old.private);
    block
}

#[test]
fn rotation_preserves_identity_balances_and_serialized_history() {
    let (previous, old) = previous();
    let before = bincode::serialize(&previous).unwrap();
    let new = keypair_from_seed(&[12; 32]);
    let block = rotation(&previous, &old, &new);
    block.validate_format().unwrap();
    block.validate_signing_grant(Some(&previous)).unwrap();
    assert_eq!(block.account, previous.account);
    assert_eq!(block.brn_spent, previous.brn_spent);
    assert_eq!(block.trst_balance, previous.trst_balance);
    assert_eq!(block.representative, previous.representative);
    assert!(burst_crypto::verify_signature(
        block.hash.as_bytes(),
        &block.signature,
        &old.public
    ));
    let decoded: StateBlock = bincode::deserialize(&bincode::serialize(&block).unwrap()).unwrap();
    assert_eq!(decoded.hash, decoded.compute_hash());
    assert_eq!(
        decoded.successor_authority().unwrap().public_key,
        new.public
    );
    let restored: StateBlock = bincode::deserialize(&before).unwrap();
    assert_eq!(bincode::serialize(&restored).unwrap(), before);
    assert_eq!(restored.hash, restored.compute_hash());
}

#[test]
fn old_authority_cannot_author_successors_or_skip_a_rotation_generation() {
    let (previous, old) = previous();
    let new = keypair_from_seed(&[12; 32]);
    let rotated = rotation(&previous, &old, &new);
    let mut next = previous.clone();
    next.block_type = BlockType::ChangeRepresentative;
    next.previous = rotated.hash;
    assert!(next.validate_signing_grant(Some(&rotated)).is_err());
    next.set_account_authority(&rotated.successor_authority().unwrap())
        .unwrap();
    next.validate_signing_grant(Some(&rotated)).unwrap();
    let third = keypair_from_seed(&[13; 32]);
    let rotated_again = rotation(&rotated, &new, &third);
    rotated_again
        .validate_signing_grant(Some(&rotated))
        .unwrap();
    next.previous = rotated_again.hash;
    assert!(next.validate_signing_grant(Some(&rotated_again)).is_err());
    next.set_account_authority(&rotated_again.successor_authority().unwrap())
        .unwrap();
    next.validate_signing_grant(Some(&rotated_again)).unwrap();
}

#[test]
fn new_key_approval_is_bound_to_the_exact_rotation_and_economic_state() {
    let (previous, old) = previous();
    let new = keypair_from_seed(&[12; 32]);
    let block = rotation(&previous, &old, &new);
    for field in 0..7 {
        let mut changed = block.clone();
        match field {
            0 => changed.previous = BlockHash::new([22; 32]),
            1 => changed.payment_epoch = BlockHash::new([22; 32]),
            2 => changed.account = derive_address(&keypair_from_seed(&[22; 32]).public),
            3 => changed.link = BlockHash::new([22; 32]),
            4 => changed.brn_spent += 1,
            5 => changed.trst_balance += 1,
            _ => changed.representative = derive_address(&new.public),
        }
        changed.hash = changed.compute_hash();
        changed.signature = sign_message(changed.hash.as_bytes(), &old.private);
        assert!(changed.verify_rotation_proof().is_err(), "field {field}");
    }
    let mut changed = block.clone();
    changed.trst_balance += 1;
    let proof = sign_message(&changed.rotation_intent().unwrap(), &new.private);
    changed.set_operation_payload(proof.as_bytes()).unwrap();
    changed.verify_rotation_proof().unwrap();
    assert!(changed.validate_signing_grant(Some(&previous)).is_err());
}

#[test]
fn malformed_authority_envelopes_fail_without_panicking() {
    let (previous, old) = previous();
    let new = keypair_from_seed(&[12; 32]);
    let block = rotation(&previous, &old, &new);
    for length in 0..block.delegation_payload.len() {
        let mut changed = block.clone();
        changed.delegation_payload.truncate(length);
        assert!(changed.validate_format().is_err());
    }
}
