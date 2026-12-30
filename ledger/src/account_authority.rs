//! Versioned account signing authority, independent of account identity.
//!
//! Signatures authenticate bytes. Only validated predecessor continuity and
//! consensus establish that an authority is current.

use crate::{BlockType, StateBlock};
use burst_types::{BlockHash, PublicKey, Signature};

pub const AUTHORITY_BLOCK_VERSION: u8 = 10;
/// Account authority is part of the fresh-network baseline, including Live.
pub const ACCOUNT_AUTHORITY_ENABLED: bool = true;
const PREFIX: &[u8] = b"BURST/account-authority/v1\0";
const HEADER: usize = PREFIX.len() + 64;

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AccountAuthority {
    pub public_key: PublicKey,
    pub generation: BlockHash,
}

impl StateBlock {
    /// The claimed author, which must also match the authenticated predecessor.
    pub fn account_authority(&self) -> Result<AccountAuthority, &'static str> {
        if self.version == AUTHORITY_BLOCK_VERSION {
            let bytes = &self.delegation_payload;
            if bytes.len() < HEADER || !bytes.starts_with(PREFIX) {
                return Err("missing account authority envelope");
            }
            let key = bytes[PREFIX.len()..PREFIX.len() + 32].try_into().unwrap();
            if key == [0; 32] {
                return Err("zero account authority key");
            }
            Ok(AccountAuthority {
                public_key: PublicKey(key),
                generation: BlockHash::new(bytes[PREFIX.len() + 32..HEADER].try_into().unwrap()),
            })
        } else if self.version == crate::CURRENT_BLOCK_VERSION {
            Ok(AccountAuthority {
                public_key: PublicKey(
                    burst_crypto::decode_address(self.account.as_str())
                        .ok_or("invalid account address")?,
                ),
                generation: BlockHash::ZERO,
            })
        } else {
            Err("unsupported authority version")
        }
    }

    /// Operation bytes inside the versioned envelope. Legacy blocks are intact.
    pub fn operation_payload(&self) -> Result<&[u8], &'static str> {
        if self.version == AUTHORITY_BLOCK_VERSION {
            self.account_authority()?;
        }
        Ok(if self.version == AUTHORITY_BLOCK_VERSION {
            &self.delegation_payload[HEADER..]
        } else {
            &self.delegation_payload
        })
    }

    /// Set the claimed authority before signing. This grants no authority itself.
    pub fn set_account_authority(
        &mut self,
        authority: &AccountAuthority,
    ) -> Result<(), &'static str> {
        let operation = self.operation_payload()?.to_vec();
        self.version = AUTHORITY_BLOCK_VERSION;
        self.delegation_payload = PREFIX.to_vec();
        self.delegation_payload
            .extend_from_slice(authority.public_key.as_bytes());
        self.delegation_payload
            .extend_from_slice(authority.generation.as_bytes());
        self.delegation_payload.extend_from_slice(&operation);
        Ok(())
    }

    pub fn set_operation_payload(&mut self, operation: &[u8]) -> Result<(), &'static str> {
        self.account_authority()?;
        if self.version == AUTHORITY_BLOCK_VERSION {
            self.delegation_payload.truncate(HEADER);
            self.delegation_payload.extend_from_slice(operation);
        } else {
            self.delegation_payload = operation.to_vec();
        }
        Ok(())
    }

    /// Authority a successor must carry, after this block has been authenticated.
    pub fn successor_authority(&self) -> Result<AccountAuthority, &'static str> {
        if self.block_type == BlockType::RotateKey {
            Ok(AccountAuthority {
                public_key: PublicKey(*self.link.as_bytes()),
                generation: self.hash,
            })
        } else {
            self.account_authority()
        }
    }

    /// Domain-separated intent for possession of the replacement key. The outer
    /// signature binds the resulting possession proof as well as all block fields.
    pub fn rotation_intent(&self) -> Result<Vec<u8>, &'static str> {
        if self.block_type != BlockType::RotateKey || self.version != AUTHORITY_BLOCK_VERSION {
            return Err("expected a key rotation");
        }
        let mut intent = self.clone();
        intent.set_operation_payload(&[0; 64])?;
        let mut bytes = b"BURST/account-key-rotation/v1\0".to_vec();
        bytes.extend_from_slice(intent.compute_hash().as_bytes());
        Ok(bytes)
    }

    pub(crate) fn validate_rotation(&self) -> Result<(), &'static str> {
        if self.version != AUTHORITY_BLOCK_VERSION
            || self.previous.is_zero()
            || self.link.is_zero()
            || !self.origin.is_zero()
            || !self.transaction.is_zero()
            || !self.release_sources.is_empty()
            || self.payment_epoch.is_zero()
        {
            return Err("invalid account key rotation");
        }
        let new_key = PublicKey(*self.link.as_bytes());
        if self.account_authority()?.public_key == new_key {
            return Err("replacement key must differ");
        }
        if self.operation_payload()?.len() != 64 {
            return Err("invalid replacement key proof length");
        }
        Ok(())
    }

    pub fn verify_rotation_proof(&self) -> Result<(), &'static str> {
        self.validate_rotation()?;
        let new_key = PublicKey(*self.link.as_bytes());
        let proof: [u8; 64] = self
            .operation_payload()?
            .try_into()
            .map_err(|_| "invalid replacement key proof length")?;
        if !burst_crypto::verify_signature(&self.rotation_intent()?, &Signature(proof), &new_key) {
            return Err("invalid replacement key proof");
        }
        Ok(())
    }
}
