//! Two-party account key replacement. Only public drafts and signatures need
//! to pass between the current signer and the replacement signer.

use crate::{NodeClient, WalletError};
use burst_ledger::{account_authority::AccountAuthority, BlockType, StateBlock};
use burst_types::{BlockHash, KeyPair, PublicKey, Signature, Timestamp, TxHash};

fn invalid(message: impl ToString) -> WalletError {
    WalletError::Signing(message.to_string())
}

/// Construct an exact intent from an authenticated predecessor. The caller must
/// establish that the predecessor, economic epoch and parameters are current.
pub fn prepare(
    predecessor: &StateBlock,
    replacement: &PublicKey,
    payment_epoch: BlockHash,
    params_hash: BlockHash,
    now: Timestamp,
) -> Result<StateBlock, WalletError> {
    if predecessor.hash.is_zero()
        || predecessor.hash != predecessor.compute_hash()
        || payment_epoch.is_zero()
        || params_hash.is_zero()
        || now < predecessor.timestamp
    {
        return Err(invalid("invalid rotation context"));
    }
    let mut block = predecessor.clone();
    block
        .set_account_authority(&predecessor.successor_authority().map_err(invalid)?)
        .map_err(invalid)?;
    block.block_type = BlockType::RotateKey;
    block.previous = predecessor.hash;
    block.signing_grant = predecessor.active_signing_grant();
    block.link = BlockHash::new(replacement.0);
    block.origin = TxHash::ZERO;
    block.transaction = TxHash::ZERO;
    block.target_head = BlockHash::ZERO;
    block.merge_sources.clear();
    block.release_sources.clear();
    block.payment_epoch = payment_epoch;
    block.params_hash = params_hash;
    block.timestamp = now;
    block.work = 0;
    block.signature = Signature([0; 64]);
    block.set_operation_payload(&[0; 64]).map_err(invalid)?;
    block.validate_format().map_err(invalid)?;
    block.hash = block.compute_hash();
    Ok(block)
}

/// Approve only the exact draft the user reviewed. The replacement secret stays
/// with this caller. The returned proof does not authorize other operations.
pub fn approve(draft: &StateBlock, replacement: &KeyPair) -> Result<Signature, WalletError> {
    draft.validate_format().map_err(invalid)?;
    if draft.block_type != BlockType::RotateKey
        || draft.hash != draft.compute_hash()
        || draft.link.as_bytes() != replacement.public.as_bytes()
        || burst_crypto::public_from_private(&replacement.private) != replacement.public
    {
        return Err(invalid("replacement key or reviewed rotation differs"));
    }
    Ok(burst_crypto::sign_message(
        &draft.rotation_intent().map_err(invalid)?,
        &replacement.private,
    ))
}

/// Complete the reviewed rotation with the existing authority. This does not
/// submit, confirm or delete either key. Consensus must confirm before cutover.
pub fn authorize(
    mut draft: StateBlock,
    predecessor: &StateBlock,
    proof: &Signature,
    current: &KeyPair,
) -> Result<StateBlock, WalletError> {
    if draft.hash != draft.compute_hash()
        || draft.account_authority().map_err(invalid)?.public_key != current.public
        || burst_crypto::public_from_private(&current.private) != current.public
    {
        return Err(invalid("current authority or rotation draft differs"));
    }
    draft
        .set_operation_payload(proof.as_bytes())
        .map_err(invalid)?;
    draft.validate_format().map_err(invalid)?;
    draft
        .validate_signing_grant(Some(predecessor))
        .map_err(invalid)?;
    draft.hash = draft.compute_hash();
    draft.signature = burst_crypto::sign_message(draft.hash.as_bytes(), &current.private);
    Ok(draft)
}

impl NodeClient {
    /// Resolve the successor authority of the confirmed account head. Pending
    /// heads are refused so an RPC acceptance cannot complete custody release.
    pub async fn confirmed_account_authority(
        &self,
        account: &burst_types::WalletAddress,
    ) -> Result<AccountAuthority, WalletError> {
        let state = self.signing_state(account).await?;
        let info = self
            .rpc_call(
                "block_info",
                serde_json::json!({
                    "hash": state.head.to_string(), "include_signed_block": true
                }),
            )
            .await?;
        if info["confirmed"] != true {
            return Err(invalid("account head is not confirmed"));
        }
        let block: StateBlock = serde_json::from_str(
            info["signed_block"]
                .as_str()
                .ok_or_else(|| invalid("confirmed account block is missing"))?,
        )
        .map_err(invalid)?;
        crate::offline::validate_signed_block(&block)?;
        if block.hash != state.head || &block.account != account {
            return Err(invalid("confirmed account block identity differs"));
        }
        block.successor_authority().map_err(invalid)
    }

    /// Bind a stable account to authority obtained from its confirmed rotation.
    /// This is local selection, not proof of network confirmation.
    pub fn with_account_authority(
        mut self,
        account: burst_types::WalletAddress,
        authority: AccountAuthority,
    ) -> Self {
        self.account_authority = Some((account, authority));
        self
    }

    pub(crate) fn signing_account(
        &self,
        keys: &KeyPair,
    ) -> Result<burst_types::WalletAddress, WalletError> {
        if burst_crypto::public_from_private(&keys.private) != keys.public {
            return Err(invalid("signing keypair mismatch"));
        }
        match &self.account_authority {
            Some((account, authority)) if authority.public_key == keys.public => {
                Ok(account.clone())
            }
            Some(_) => Err(invalid("key does not match selected account authority")),
            None => Ok(burst_crypto::derive_address(&keys.public)),
        }
    }

    pub(crate) fn sign_account_block(
        &self,
        mut block: StateBlock,
        keys: &KeyPair,
    ) -> Result<StateBlock, WalletError> {
        if block.account != self.signing_account(keys)? {
            return Err(invalid("block differs from selected account"));
        }
        if let Some((_, authority)) = &self.account_authority {
            block.set_account_authority(authority).map_err(invalid)?;
        }
        block.hash = block.compute_hash();
        Ok(crate::transaction_builder::sign_state_block(
            block,
            &keys.private,
        ))
    }
}
