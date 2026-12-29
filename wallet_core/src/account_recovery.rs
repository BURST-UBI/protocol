//! Portable stable account identity alongside an encrypted replacement key.
//! The signed descriptor detects changes to recovery metadata. It is not a
//! consensus proof: reconnect to the pinned chain before using the key.

use crate::{keystore, NodeClient, WalletError};
use burst_ledger::account_authority::AccountAuthority;
use burst_types::{BlockHash, KeyPair, PublicKey, Signature, WalletAddress};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountDescriptor {
    pub version: u8,
    pub genesis: BlockHash,
    pub account: WalletAddress,
    pub public_key: PublicKey,
    pub generation: BlockHash,
    pub signature: Signature,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountRecovery {
    pub account: AccountDescriptor,
    pub key: keystore::KeystoreFile,
}

fn invalid(message: impl ToString) -> WalletError {
    WalletError::Key(message.to_string())
}

impl AccountDescriptor {
    fn payload(&self) -> Result<Vec<u8>, WalletError> {
        if self.version != 1 || self.genesis.is_zero() {
            return Err(invalid("unsupported or incomplete account descriptor"));
        }
        let account = burst_crypto::decode_address(self.account.as_str())
            .ok_or_else(|| invalid("invalid recovery account"))?;
        let mut bytes = b"BURST/account-recovery/v1\0".to_vec();
        bytes.extend_from_slice(self.genesis.as_bytes());
        bytes.extend_from_slice(&account);
        bytes.extend_from_slice(self.public_key.as_bytes());
        bytes.extend_from_slice(self.generation.as_bytes());
        Ok(bytes)
    }

    /// Record an authority already established from confirmed chain state.
    /// Possession of this descriptor alone cannot establish that authority.
    pub fn create(
        genesis: BlockHash,
        account: WalletAddress,
        authority: AccountAuthority,
        keys: &KeyPair,
    ) -> Result<Self, WalletError> {
        if authority.public_key != keys.public
            || burst_crypto::public_from_private(&keys.private) != keys.public
        {
            return Err(invalid("recovery key differs from account authority"));
        }
        let mut value = Self {
            version: 1,
            genesis,
            account,
            public_key: keys.public.clone(),
            generation: authority.generation,
            signature: Signature([0; 64]),
        };
        value.signature = burst_crypto::sign_message(&value.payload()?, &keys.private);
        Ok(value)
    }

    pub fn verify(&self) -> Result<(), WalletError> {
        if !burst_crypto::verify_signature(&self.payload()?, &self.signature, &self.public_key) {
            return Err(invalid("account recovery metadata was changed"));
        }
        Ok(())
    }

    pub fn authority(&self) -> AccountAuthority {
        AccountAuthority {
            public_key: self.public_key.clone(),
            generation: self.generation,
        }
    }

    /// Check the pinned chain and its confirmed current key before binding a client.
    /// Node RPC trust is the same as for other wallet signing-state queries.
    pub async fn connect(&self, node_url: &str) -> Result<NodeClient, WalletError> {
        self.verify()?;
        let client = NodeClient::new(node_url)?;
        let genesis = client
            .rpc_call(
                "block_info",
                serde_json::json!({"hash":self.genesis.to_string()}),
            )
            .await?;
        if genesis["confirmed"] != true {
            return Err(invalid("recovery chain genesis is not confirmed"));
        }
        let authority = client.confirmed_account_authority(&self.account).await?;
        if authority != self.authority() {
            return Err(invalid(
                "recovery key is no longer the confirmed account authority",
            ));
        }
        Ok(client.with_account_authority(self.account.clone(), authority))
    }
}

impl AccountRecovery {
    pub fn encrypt(
        account: AccountDescriptor,
        keys: &KeyPair,
        password: &str,
    ) -> Result<Self, WalletError> {
        account.verify()?;
        if account.public_key != keys.public
            || burst_crypto::public_from_private(&keys.private) != keys.public
        {
            return Err(invalid("recovery descriptor and secret do not match"));
        }
        Ok(Self {
            account,
            key: keystore::encrypt_keystore(&keys.private.0, password)?,
        })
    }

    /// Recover the secret locally. Call descriptor.connect before signing.
    pub fn decrypt(&self, password: &str) -> Result<KeyPair, WalletError> {
        self.account.verify()?;
        let private = keystore::decrypt_keystore(&self.key, password)?;
        let keys = burst_crypto::keypair_from_private(burst_types::PrivateKey(private));
        if keys.public != self.account.public_key {
            return Err(invalid(
                "recovery descriptor and encrypted key do not match",
            ));
        }
        Ok(keys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn descriptor_keeps_stable_identity_and_rejects_edits() {
        let original = burst_crypto::keypair_from_seed(&[11; 32]);
        let replacement = burst_crypto::keypair_from_seed(&[12; 32]);
        let descriptor = AccountDescriptor::create(
            BlockHash::new([1; 32]),
            burst_crypto::derive_address(&original.public),
            AccountAuthority {
                public_key: replacement.public.clone(),
                generation: BlockHash::new([2; 32]),
            },
            &replacement,
        )
        .unwrap();
        descriptor.verify().unwrap();
        assert_ne!(
            descriptor.account,
            burst_crypto::derive_address(&replacement.public)
        );
        for field in 0..5 {
            let mut changed = descriptor.clone();
            match field {
                0 => changed.account = burst_crypto::derive_address(&replacement.public),
                1 => changed.genesis = BlockHash::new([3; 32]),
                2 => changed.generation = BlockHash::new([4; 32]),
                3 => changed.public_key = original.public.clone(),
                _ => changed.version = 2,
            }
            assert!(changed.verify().is_err());
        }
    }
    #[test]
    fn encrypted_recovery_round_trips_without_changing_account() {
        let keys = burst_crypto::keypair_from_seed(&[12; 32]);
        let account =
            burst_crypto::derive_address(&burst_crypto::keypair_from_seed(&[11; 32]).public);
        let descriptor = AccountDescriptor::create(
            BlockHash::new([1; 32]),
            account.clone(),
            AccountAuthority {
                public_key: keys.public.clone(),
                generation: BlockHash::new([2; 32]),
            },
            &keys,
        )
        .unwrap();
        let recovery =
            AccountRecovery::encrypt(descriptor, &keys, "recovery test password").unwrap();
        let bytes = serde_json::to_vec(&recovery).unwrap();
        let restored: AccountRecovery = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(restored.account.account, account);
        assert_eq!(
            restored.decrypt("recovery test password").unwrap().public,
            keys.public
        );
        assert!(restored.decrypt("wrong password").is_err());
    }
}
