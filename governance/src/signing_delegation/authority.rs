//! Versioned owner authority inside grants, preserving legacy serialized records.
use super::*;

const HEADER: &[u8] = b"BURST/delegation-authority/v1\0";
const HEADER_LEN: usize = HEADER.len() + 96;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorityBinding {
    pub public_key: PublicKey,
    pub generation: BlockHash,
}

impl Grant {
    // Keep the legacy grant fields explicit alongside stable owner and recipient identities.
    #[allow(clippy::too_many_arguments)]
    pub fn create_for_account(
        keys: &KeyPair,
        owner: WalletAddress,
        authority: AuthorityBinding,
        recipient: &WalletAddress,
        delegate: PublicKey,
        scope: KeyScope,
        generation: u64,
        network: NetworkId,
        genesis: BlockHash,
    ) -> Result<Self, String> {
        if keys.public != authority.public_key
            || burst_crypto::public_from_private(&keys.private) != keys.public
        {
            return Err("delegation authority key mismatch".into());
        }
        let recipient =
            burst_crypto::decode_address(recipient.as_str()).ok_or("invalid recipient")?;
        let secondary = burst_crypto::generate_keypair();
        let mut envelope = HEADER.to_vec();
        envelope.extend_from_slice(authority.public_key.as_bytes());
        envelope.extend_from_slice(authority.generation.as_bytes());
        envelope.extend_from_slice(&recipient);
        let mut grant = Self {
            network,
            genesis,
            owner,
            delegate,
            secondary: secondary.public,
            scope,
            generation,
            envelope,
            signature: Signature([0; 64]),
        };
        grant.finish_encryption(keys, &secondary.private)?;
        grant.verify()?;
        Ok(grant)
    }

    pub(super) fn authority_header(&self) -> Result<&[u8], String> {
        if self.envelope.starts_with(HEADER) {
            self.envelope
                .get(..HEADER_LEN)
                .ok_or_else(|| "truncated delegation authority".into())
        } else {
            Ok(&[])
        }
    }
    pub(super) fn encrypted_key(&self) -> Result<&[u8], String> {
        Ok(&self.envelope[self.authority_header()?.len()..])
    }
    pub fn authority_binding(&self) -> Result<Option<AuthorityBinding>, String> {
        let header = self.authority_header()?;
        if header.is_empty() {
            return Ok(None);
        }
        let offset = HEADER.len();
        Ok(Some(AuthorityBinding {
            public_key: PublicKey(header[offset..offset + 32].try_into().unwrap()),
            generation: BlockHash::new(header[offset + 32..offset + 64].try_into().unwrap()),
        }))
    }
    pub fn recipient(&self) -> Result<WalletAddress, String> {
        let header = self.authority_header()?;
        if header.is_empty() {
            return Ok(burst_crypto::derive_address(&self.delegate));
        }
        Ok(burst_crypto::derive_address(&PublicKey(
            header[HEADER_LEN - 32..].try_into().unwrap(),
        )))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AuthorizedRevocation {
    pub revocation: Revocation,
    pub authority: AuthorityBinding,
}
impl AuthorizedRevocation {
    pub fn create(
        keys: &KeyPair,
        owner: WalletAddress,
        authority: AuthorityBinding,
        scope: KeyScope,
        generation: u64,
        network: NetworkId,
        genesis: BlockHash,
    ) -> Result<Self, String> {
        if keys.public != authority.public_key
            || burst_crypto::public_from_private(&keys.private) != keys.public
        {
            return Err("revocation authority key mismatch".into());
        }
        let mut value = Self {
            revocation: Revocation {
                network,
                genesis,
                owner,
                scope,
                generation,
                signature: Signature([0; 64]),
            },
            authority,
        };
        value.revocation.signature = burst_crypto::sign_message(&value.payload()?, &keys.private);
        value.verify()?;
        Ok(value)
    }
    fn payload(&self) -> Result<Vec<u8>, String> {
        let mut bytes = b"BURST/delegation-revoke/v2\0".to_vec();
        bytes.extend_from_slice(&self.revocation.payload()?);
        bytes.extend_from_slice(self.authority.public_key.as_bytes());
        bytes.extend_from_slice(self.authority.generation.as_bytes());
        Ok(bytes)
    }
    pub fn verify(&self) -> Result<(), String> {
        if !burst_crypto::verify_signature(
            &self.payload()?,
            &self.revocation.signature,
            &self.authority.public_key,
        ) {
            return Err("invalid authority revocation signature".into());
        }
        Ok(())
    }
}
impl DelegationAuthority {
    pub fn apply_authorized_revocation(
        &mut self,
        value: &AuthorizedRevocation,
    ) -> Result<(), String> {
        value.verify()?;
        self.apply_checked_revocation(&value.revocation)
    }
}

#[cfg(test)]
mod tests {
    use super::super::operation::DelegationOperation;
    use super::*;
    #[test]
    fn rotated_owner_and_recipient_preserve_identity_and_bind_exact_authority() {
        let old = burst_crypto::keypair_from_seed(&[31; 32]);
        let owner = burst_crypto::derive_address(&old.public);
        let new = burst_crypto::keypair_from_seed(&[32; 32]);
        let recipient_old = burst_crypto::keypair_from_seed(&[33; 32]);
        let recipient = burst_crypto::derive_address(&recipient_old.public);
        let recipient_new = burst_crypto::keypair_from_seed(&[34; 32]);
        let binding = AuthorityBinding {
            public_key: new.public.clone(),
            generation: BlockHash::new([9; 32]),
        };
        let scope = KeyScope::Parameter(crate::GovernableParam::BrnRate);
        let grant = Grant::create_for_account(
            &new,
            owner.clone(),
            binding.clone(),
            &recipient,
            recipient_new.public.clone(),
            scope.clone(),
            1,
            NetworkId::Dev,
            BlockHash::new([1; 32]),
        )
        .unwrap();
        assert_eq!(grant.owner, owner);
        assert_eq!(grant.recipient().unwrap(), recipient);
        assert!(grant.decrypt(&recipient_old.private).is_err());
        let secondary = grant.decrypt(&recipient_new.private).unwrap();
        let ballot = DelegatedBallot::sign(
            &grant,
            &secondary,
            TxHash::new([2; 32]),
            burst_transactions::governance::GovernanceVote::Yea,
        )
        .unwrap();
        grant
            .verify_candidate_ballot(&ballot, Some(&crate::GovernableParam::BrnRate))
            .unwrap();
        let operation = DelegationOperation::Grant(grant.clone());
        let decoded = DelegationOperation::decode(&operation.encode().unwrap()).unwrap();
        decoded
            .validate_authority(&new.public, binding.generation)
            .unwrap();
        assert!(decoded
            .validate_authority(&old.public, binding.generation)
            .is_err());
        assert!(decoded
            .validate_authority(&new.public, BlockHash::ZERO)
            .is_err());
        for index in [
            HEADER.len(),
            HEADER.len() + 32,
            HEADER.len() + 64,
            HEADER_LEN,
        ] {
            let mut altered = grant.clone();
            altered.envelope[index] ^= 1;
            assert!(altered.verify().is_err());
        }
        let mut state = DelegationAuthority::new(NetworkId::Dev, grant.genesis).unwrap();
        state.apply_grant(grant.clone()).unwrap();
        let saved = state.save().unwrap();
        state = DelegationAuthority::restore(NetworkId::Dev, grant.genesis, &saved).unwrap();
        assert_eq!(
            state
                .active_grant(
                    &owner,
                    &ballot.proposal,
                    Some(&crate::GovernableParam::BrnRate)
                )
                .unwrap()
                .recipient()
                .unwrap(),
            recipient
        );
        let revoke = AuthorizedRevocation::create(
            &new,
            owner.clone(),
            binding.clone(),
            scope.clone(),
            2,
            NetworkId::Dev,
            grant.genesis,
        )
        .unwrap();
        state.apply_authorized_revocation(&revoke).unwrap();
        assert!(state
            .active_grant(
                &owner,
                &ballot.proposal,
                Some(&crate::GovernableParam::BrnRate)
            )
            .is_none());
        assert!(state.apply_grant(grant).is_err());
        let operation = DelegationOperation::AuthorizedRevoke(revoke);
        DelegationOperation::decode(&operation.encode().unwrap())
            .unwrap()
            .validate_authority(&new.public, binding.generation)
            .unwrap();
    }
    #[test]
    fn legacy_grants_keep_their_encoding_and_need_original_authority() {
        let owner = burst_crypto::keypair_from_seed(&[41; 32]);
        let recipient = burst_crypto::keypair_from_seed(&[42; 32]);
        let grant = Grant::create(
            &owner,
            recipient.public.clone(),
            KeyScope::Parameter(crate::GovernableParam::BrnRate),
            1,
            NetworkId::Dev,
            BlockHash::new([3; 32]),
        )
        .unwrap();
        assert!(grant.authority_binding().unwrap().is_none());
        assert_eq!(
            grant.recipient().unwrap(),
            burst_crypto::derive_address(&recipient.public)
        );
        assert_eq!(
            Grant::decode(&grant.encode().unwrap())
                .unwrap()
                .encode()
                .unwrap(),
            grant.encode().unwrap()
        );
        let operation = DelegationOperation::Grant(grant);
        operation
            .validate_authority(&owner.public, BlockHash::ZERO)
            .unwrap();
        assert!(operation
            .validate_authority(&owner.public, BlockHash::new([4; 32]))
            .is_err());
    }
}
