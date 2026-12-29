//! Bounded delegation operations carried by primary-signed account blocks.

use super::{
    authority::{AuthorityBinding, AuthorizedRevocation},
    DelegatedBallot, Grant, KeyScope, Revocation,
};
use bincode::Options;
use burst_types::{BlockHash, NetworkId, TxHash, WalletAddress};
use serde::{Deserialize, Serialize};

pub const MAX_OPERATION_BYTES: usize = 1024;
pub const LEDGER_DELEGATION_ENABLED: bool = false;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum DelegationOperation {
    Grant(Grant),
    Revoke(Revocation),
    /// The recipient's account carries a secondary-signed candidate. Its
    /// explicit grant-block dependency supplies the historical key proof.
    Ballot {
        ballot: DelegatedBallot,
        grant_block: BlockHash,
    },
    AuthorizedRevoke(AuthorizedRevocation),
}

impl DelegationOperation {
    pub fn identity(&self) -> Option<(NetworkId, BlockHash, &WalletAddress, &KeyScope)> {
        match self {
            Self::Grant(value) => Some((value.network, value.genesis, &value.owner, &value.scope)),
            Self::Revoke(value) => Some((value.network, value.genesis, &value.owner, &value.scope)),
            Self::AuthorizedRevoke(value) => {
                let r = &value.revocation;
                Some((r.network, r.genesis, &r.owner, &r.scope))
            }
            Self::Ballot { .. } => None,
        }
    }

    /// Bind the detached proof to the authority of its containing account block.
    pub fn validate_authority(
        &self,
        public_key: &burst_types::PublicKey,
        generation: BlockHash,
    ) -> Result<(), String> {
        let expected = AuthorityBinding {
            public_key: public_key.clone(),
            generation,
        };
        let binding = match self {
            Self::Grant(grant) => grant.authority_binding()?,
            Self::AuthorizedRevoke(value) => Some(value.authority.clone()),
            Self::Revoke(_) => None,
            Self::Ballot { .. } => return Ok(()),
        };
        if let Some(binding) = binding {
            if binding != expected {
                return Err("delegation authority differs from account block".into());
            }
        } else if let Some((_, _, owner, _)) = self.identity() {
            if burst_crypto::derive_address(public_key) != *owner || !generation.is_zero() {
                return Err("legacy delegation needs the original account authority".into());
            }
        }
        Ok(())
    }

    pub fn proposal(&self) -> Option<TxHash> {
        match self.identity()?.3 {
            KeyScope::Proposal(hash) => Some(*hash),
            _ => None,
        }
    }

    /// Check grant/revocation signatures or a ballot's reference structure.
    /// Ballot signatures need the historical grant and are checked separately.
    /// The containing account block's signer and ledger dependencies are not
    /// authenticated by this method.
    pub fn validate_envelope(&self) -> Result<(), String> {
        match self {
            Self::Grant(value) => value.verify(),
            Self::Revoke(value) => value.verify(),
            Self::AuthorizedRevoke(value) => value.verify(),
            Self::Ballot {
                ballot,
                grant_block,
            } => {
                if grant_block.is_zero()
                    || ballot.proposal.is_zero()
                    || ballot.grant.is_zero()
                    || burst_crypto::decode_address(ballot.owner.as_str()).is_none()
                {
                    return Err("invalid delegated ballot references".into());
                }
                Ok(())
            }
        }
    }

    pub fn encode(&self) -> Result<Vec<u8>, String> {
        self.validate_envelope()?;
        let bytes = bincode::serialize(self).map_err(|error| error.to_string())?;
        if bytes.len() > MAX_OPERATION_BYTES {
            return Err("delegation operation is oversized".into());
        }
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_OPERATION_BYTES {
            return Err("delegation operation is oversized".into());
        }
        let value: Self = bincode::DefaultOptions::new()
            .with_fixint_encoding()
            .with_limit(MAX_OPERATION_BYTES as u64)
            .reject_trailing_bytes()
            .deserialize(bytes)
            .map_err(|error| error.to_string())?;
        value.validate_envelope()?;
        Ok(value)
    }
}
