//! Direct bootstrap identity withdrawal, shared by admission and signed replay.
use burst_brn::BrnEngine;
use burst_ledger::{BlockType, StateBlock};
use burst_types::{NetworkId, ProtocolParams, WalletState};
use burst_verification::{bootstrap::BootstrapPhase, VerificationOrchestrator};

use crate::verification_commit::ledger::Ledger;

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply(
    ledger: &mut impl Ledger,
    block: &StateBlock,
    params: &ProtocolParams,
    network: NetworkId,
    phase: BootstrapPhase,
    verified_count: u64,
    verification: &mut VerificationOrchestrator,
    brn: &mut BrnEngine,
) -> Result<(), String> {
    let creator = crate::genesis_key::genesis_address(network);
    if block.block_type != BlockType::CreatorUnverify
        || block.account != creator
        || !phase.permits_creator(verified_count, params.effective_bootstrap_threshold())
        || !ledger
            .get_account(&creator)
            .map_err(|e| e.to_string())?
            .state
            .is_verified()
    {
        return Err("creator unverification authority is unavailable".into());
    }
    let target = crate::block_economics::wallet_from_link(&block.link)
        .ok_or("invalid unverification target")?;
    if target == creator {
        return Err("creator cannot unverify itself; use permanent handover".into());
    }
    let mut account = ledger.get_account(&target).map_err(|e| e.to_string())?;
    if !account.state.is_verified() || account.head != block.target_head {
        return Err(
            "wallet is not verified or its head changed; review unverification again".into(),
        );
    }
    if account
        .verified_at
        .is_none_or(|verified_at| block.timestamp < verified_at)
    {
        return Err("unverification predates the latest verification".into());
    }
    if !block.target_head.is_zero() {
        let dependency: StateBlock = bincode::deserialize(
            &ledger
                .get_block(&block.target_head)
                .map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        crate::endorsement_commit::validate_target_head(block, &target, &dependency)?;
        if block.timestamp < dependency.timestamp {
            return Err("unverification predates target activity".into());
        }
    }
    let before = verification.storage_clone();
    verification.begin_record_changes();
    verification
        .creator_unverify(&target)
        .map_err(|e| e.to_string())?;
    brn.deactivate_wallet(&target, block.timestamp)
        .map_err(|e| e.to_string())?;
    account.state = WalletState::Deactivated;
    ledger.put_account(&account).map_err(|e| e.to_string())?;
    crate::verification_commit::dependencies::record_identity(ledger, &target, block.hash)?;
    ledger
        .persist_verification(&before, verification)
        .map_err(|e| e.to_string())
}

/// A new admission belongs after the certified withdrawal, never in the same cut.
pub(crate) fn require_settled_withdrawal(
    ledger: &impl Ledger,
    block: &StateBlock,
    target: &burst_types::WalletAddress,
) -> Result<(), String> {
    let key = crate::verification_commit::dependencies::identity_key(target);
    let Some(bytes) = ledger.get_meta(&key).map_err(|e| e.to_string())? else {
        return Ok(());
    };
    let hash = burst_types::BlockHash::new(
        bytes
            .as_slice()
            .try_into()
            .map_err(|_| "invalid identity source")?,
    );
    let source: StateBlock =
        bincode::deserialize(&ledger.get_block(&hash).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    if source.hash != hash || source.compute_hash() != hash {
        return Err("identity source mismatch".into());
    }
    if source.block_type == BlockType::CreatorUnverify
        && source.payment_epoch == block.payment_epoch
    {
        return Err(
            "creator unverification awaits its certified checkpoint; retry reverification".into(),
        );
    }
    Ok(())
}
