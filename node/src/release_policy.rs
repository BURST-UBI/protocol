//! Feature availability: a protocol-wide enable flag or experimental-testnet
//! on Dev/Test. Account authority is part of the standard fresh-network baseline.

use burst_types::NetworkId;

const fn experimental(network: NetworkId) -> bool {
    cfg!(feature = "experimental-testnet") && matches!(network, NetworkId::Test | NetworkId::Dev)
}

pub(crate) const fn governance_content(network: NetworkId) -> bool {
    burst_governance::content::FULL_CONTENT_ENABLED || experimental(network)
}

pub(crate) const fn delegation(network: NetworkId) -> bool {
    burst_governance::signing_delegation::operation::LEDGER_DELEGATION_ENABLED
        || experimental(network)
}

pub(crate) const fn appeals(network: NetworkId) -> bool {
    burst_verification::META_CHALLENGES_ENABLED || experimental(network)
}

pub(crate) const fn account_authority(_network: NetworkId) -> bool {
    burst_ledger::account_authority::ACCOUNT_AUTHORITY_ENABLED
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_authority_is_available_on_every_network() {
        for network in [NetworkId::Live, NetworkId::Test, NetworkId::Dev] {
            assert!(account_authority(network));
        }
        assert_eq!(burst_ledger::SUPPORTED_BLOCK_VERSION, 10);
    }

    #[test]
    fn governance_policy_requires_opt_in_and_never_enables_live() {
        for policy in [governance_content, delegation, appeals] {
            assert!(!policy(NetworkId::Live));
            for network in [NetworkId::Dev, NetworkId::Test] {
                assert_eq!(policy(network), cfg!(feature = "experimental-testnet"));
            }
        }
    }
}
