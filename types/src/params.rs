//! Shared protocol parameters and network defaults.
//!
//! Governance exposes these fields through its parameter registry. Some fields
//! remain serialized but no longer affect the protocol; their comments identify them.

use crate::amount::{BRN_UNIT, TRST_UNIT};
use crate::BlockHash;
use blake2::digest::consts::U32;
use blake2::{Blake2b, Digest};
use serde::{Deserialize, Serialize};

/// Parameters whose values contribute to the network parameter hash.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtocolParams {
    // Accrual and expiry
    /// BRN accrual rate: raw units per second per verified wallet.
    /// Default: ~1 BRN/hour = 277_777_777_777_778 raw/second.
    pub brn_rate: u128,

    /// TRST expiry period in seconds from the holding's effective origin time.
    /// Merges use the oldest input's effective origin time.
    /// Default: 70 years of 365 days. Governance may choose another duration.
    /// `u64::MAX` represents an unlimited lifetime for ordinary timestamps.
    pub trst_expiry_secs: u64,

    // Verification
    /// Number of endorsers required before verification begins.
    pub endorsement_threshold: u32,

    /// BRN amount (raw) each endorser must permanently burn.
    /// Default: 336 BRN (~2 weeks' accrual at 1 BRN/hour).
    pub endorsement_burn_amount: u128,

    /// Number of verifiers randomly selected per verification.
    pub num_verifiers: u32,

    /// Fraction (as basis points, e.g., 9000 = 90%) of legitimate votes needed to pass.
    pub verification_threshold_bps: u32,

    /// BRN amount (raw) staked for a Legitimate or Illegitimate vote.
    /// Neither votes require no stake.
    /// Default: 500 BRN (~3 weeks' accrual).
    pub verifier_stake_amount: u128,

    /// Maximum number of re-votes before verification fails.
    pub max_revotes: u32,

    // Challenges
    /// BRN amount (raw) a challenger must stake to initiate a challenge.
    /// Default: 1000 BRN (~6 weeks' accrual).
    pub challenge_stake_amount: u128,

    /// Cooldown duration (seconds) for verifiers penalized for excessive Neither voting.
    /// Penalized verifiers are excluded from verifier selection for this duration.
    /// Default: 7 days = 604800 seconds.
    pub neither_penalty_cooldown_secs: u64,

    // Governance: Proposal → Voting → Cooldown → Activation
    /// Duration of the Proposal phase in seconds.
    pub governance_proposal_duration_secs: u64,

    /// Duration of the single voting phase in seconds (stored as Exploration).
    pub governance_exploration_duration_secs: u64,

    /// Duration of the Cooldown phase in seconds.
    pub governance_cooldown_duration_secs: u64,

    /// Legacy serialized field. BURST no longer has a promotion vote.
    pub governance_promotion_duration_secs: u64,

    /// Supermajority threshold for parameter governance (basis points).
    pub governance_supermajority_bps: u32,

    /// Quorum threshold: minimum fraction of verified wallets that must vote (basis points).
    pub governance_quorum_bps: u32,

    /// Number of endorsements (BRN burns) needed to advance a proposal past spam filter.
    pub governance_proposal_endorsements: u32,

    /// Legacy serialized participation statistic. It does not alter quorum.
    pub governance_ema_participation_bps: u32,

    /// BRN burned per governance endorsement, not per proposal submission.
    /// Default: 100 BRN.
    pub governance_proposal_cost: u128,

    /// Legacy serialized field. Failed proposals now require resubmission.
    pub governance_max_rounds: u32,

    /// Legacy competition duration. Proposals now advance independently using
    /// `governance_proposal_duration_secs`.
    pub governance_proposal_window_secs: u64,

    /// Propagation buffer (seconds) between voting end and vote counting.
    /// Allows late-arriving votes to propagate through the DAG before tallying.
    /// Default: 3600 (1 hour).
    pub governance_propagation_buffer_secs: u64,

    // Consti
    /// Supermajority threshold for constitutional amendments (basis points).
    /// Separate from parameter governance — can be higher or lower.
    /// Self-referential: changing this value requires hitting this same threshold.
    pub consti_supermajority_bps: u32,

    /// Quorum threshold for constitutional amendments (basis points).
    /// Separate from governance quorum — independently governable.
    pub consti_quorum_bps: u32,

    /// Normal-panel voting duration, measured from its certified activation.
    pub verification_timeout_secs: u64,

    /// Challenge-panel voting duration, measured from its certified activation.
    pub challenge_duration_secs: u64,

    /// Challenger TRST reward as a fraction of the revoked total
    /// (basis points, 100 = 1%). The reward is min(revoked × bps / 10_000,
    /// `challenge_reward_cap`).
    /// Backed by the destroyed revoked TRST, so it is never net-inflationary.
    pub challenge_reward_bps: u32,

    /// Absolute cap on the challenger TRST reward (raw units).
    pub challenge_reward_cap: u128,

    // Economic
    /// Per-operation cap on Send or Burn amounts during the verification age window.
    /// Raw units; zero disables the cap. It is not a cumulative allowance.
    pub new_wallet_spending_limit: u128,

    /// Stored spending-window value. Current node admission instead uses
    /// `new_wallet_rate_limit_duration_secs` for the spending-cap age check.
    pub new_wallet_limit_duration_secs: u64,

    /// Verified-account threshold for permanent bootstrap exit, including the creator.
    /// Enforcement caps this threshold at 50.
    pub bootstrap_exit_threshold: u32,

    // Anti-Spam
    /// Minimum proof-of-work difficulty for transaction submission.
    pub min_work_difficulty: u64,

    /// Age window currently used by new-wallet spending admission.
    pub new_wallet_rate_limit_duration_secs: u64,

    /// Minimum time (seconds) a wallet must have been verified before it is
    /// eligible to be selected as a verifier. Default: 30 days.
    pub min_verification_age_secs: u64,

    /// Penalize Neither voting strictly above this fraction of retained assignments.
    pub neither_penalty_threshold_bps: u32,

    /// Recent completed assignments retained per verifier. Zero disables tracking.
    pub neither_window_assignments: u32,

    /// Available BRN required at the selection cut, separate from the vote stake.
    pub min_verifier_brn_balance: u128,

    /// Emergency voting period, fixed when the proposal is submitted.
    pub emergency_voting_duration_secs: u64,

    /// Required emergency participation as a fraction of verified humans.
    pub emergency_quorum_bps: u32,

    /// Required emergency approval among non-abstaining votes.
    pub emergency_supermajority_bps: u32,

    /// Genesis policy: 1 requires creator-signed handover instead of a population cutoff.
    pub creator_handover_required: u32,
    /// Bootstrap authority is permanently retired when a creator handover sets this to 0.
    pub creator_bootstrap_enabled: u32,
    /// One-time raw BRN credit at first verification; zero disables future grants.
    pub initial_verified_brn: u128,
}

impl ProtocolParams {
    /// Internal authority policy. The maximum u32 is a manual-handover sentinel,
    /// never a population cutoff; ordinary profiles retain the historical cap.
    pub fn effective_bootstrap_threshold(&self) -> u32 {
        if self.creator_bootstrap_enabled == 0 {
            0
        } else if self.creator_handover_required == 1 {
            u32::MAX
        } else {
            self.bootstrap_exit_threshold.min(50)
        }
    }

    /// 1 BRN per hour expressed as raw units per second (rounded up).
    pub const BRN_RATE_1_PER_HOUR: u128 = BRN_UNIT / 3600 + 1; // 277_777_777_777_778

    /// Hash the bincode-encoded parameters with BLAKE2b-256.
    /// Peers use this hash to identify the parameter set, not executable code.
    pub fn params_hash(&self) -> BlockHash {
        let bytes = bincode::serialize(self).expect("ProtocolParams serialization is infallible");
        let mut hasher = Blake2b::<U32>::new();
        hasher.update(&bytes);
        let result = hasher.finalize();
        let mut hash = [0u8; 32];
        hash.copy_from_slice(&result);
        BlockHash::new(hash)
    }

    /// BURST UBI defaults — the intended configuration for the live network.
    pub fn burst_defaults() -> Self {
        Self {
            brn_rate: Self::BRN_RATE_1_PER_HOUR,
            trst_expiry_secs: 70 * 365 * 24 * 3600,

            endorsement_threshold: 3,
            endorsement_burn_amount: 336 * BRN_UNIT,
            num_verifiers: 7,
            verification_threshold_bps: 9000, // 90%
            verifier_stake_amount: 500 * BRN_UNIT,
            max_revotes: 3,

            challenge_stake_amount: 1000 * BRN_UNIT,
            neither_penalty_cooldown_secs: 7 * 24 * 3600, // 7 days

            governance_proposal_duration_secs: 7 * 24 * 3600, // 1 week
            governance_exploration_duration_secs: 14 * 24 * 3600, // 2 weeks
            governance_cooldown_duration_secs: 7 * 24 * 3600, // 1 week
            governance_promotion_duration_secs: 14 * 24 * 3600, // 2 weeks
            governance_supermajority_bps: 8000,               // 80%
            governance_quorum_bps: 3000,                      // 30%
            governance_proposal_endorsements: 10,
            governance_ema_participation_bps: 5000, // 50% initial assumption
            governance_proposal_cost: 100 * BRN_UNIT,
            governance_max_rounds: 3,
            governance_proposal_window_secs: 7 * 24 * 3600, // 7 days
            governance_propagation_buffer_secs: 3600,       // 1 hour

            consti_supermajority_bps: 9000,           // 90%
            consti_quorum_bps: 3000,                  // 30%
            verification_timeout_secs: 7 * 24 * 3600, // 1 week
            challenge_duration_secs: 7 * 24 * 3600,   // 1 week
            challenge_reward_bps: 100,                // 1% of revoked
            challenge_reward_cap: 2000 * TRST_UNIT,   // 2000 TRST

            new_wallet_spending_limit: 0,
            new_wallet_limit_duration_secs: 0,
            bootstrap_exit_threshold: 50,
            creator_handover_required: 0,
            creator_bootstrap_enabled: 1,
            initial_verified_brn: 100 * BRN_UNIT,

            min_work_difficulty: 0xffff_fff8_0000_0000,
            new_wallet_rate_limit_duration_secs: 30 * 24 * 3600, // 30 days
            min_verification_age_secs: 30 * 24 * 3600,           // 30 days
            neither_penalty_threshold_bps: 5000,
            neither_window_assignments: 100,
            min_verifier_brn_balance: 50 * BRN_UNIT,
            emergency_voting_duration_secs: 24 * 3600,
            emergency_quorum_bps: 9500,
            emergency_supermajority_bps: 9500,
        }
    }
}

impl ProtocolParams {
    /// Local development keeps live economic rules with cheaper proof of work.
    pub fn devnet_defaults() -> Self {
        let mut p = Self::burst_defaults();
        p.min_work_difficulty = 0xffff_f000_0000_0000;
        p
    }

    /// Testnet overrides — fast governance for interactive testing.
    pub fn testnet_defaults() -> Self {
        let mut p = Self::burst_defaults();
        p.governance_proposal_duration_secs = 30;
        p.governance_exploration_duration_secs = 60;
        p.governance_cooldown_duration_secs = 15;
        p.governance_promotion_duration_secs = 60;
        p.governance_proposal_endorsements = 0;
        p.governance_proposal_cost = 0;
        p.governance_quorum_bps = 1; // 0.01% of the eligible electorate
        p.governance_supermajority_bps = 5100; // 51%
        p.governance_propagation_buffer_secs = 5;
        p.governance_proposal_window_secs = 30;
        p.min_verification_age_secs = 0; // no age gate on testnet — fast verification
        p.min_work_difficulty = 0xffff_f000_0000_0000;
        p
    }
}

/// Default is the BURST UBI configuration.
impl Default for ProtocolParams {
    fn default() -> Self {
        Self::burst_defaults()
    }
}

#[cfg(test)]
mod spec_defaults_tests {
    use super::*;

    #[test]
    fn live_defaults_match_explicit_launch_decisions() {
        let params = ProtocolParams::burst_defaults();
        assert_eq!(params.brn_rate, ProtocolParams::BRN_RATE_1_PER_HOUR);
        assert_eq!(params.trst_expiry_secs, 2_207_520_000);
        assert_eq!(params.min_work_difficulty, 0xffff_fff8_0000_0000);
        assert_eq!(params.governance_proposal_cost, 100 * BRN_UNIT);
        assert_eq!(params.endorsement_burn_amount, 336 * BRN_UNIT);
        assert_eq!(params.verifier_stake_amount, 500 * BRN_UNIT);
        assert_eq!(params.min_verifier_brn_balance, 50 * BRN_UNIT);
        assert_eq!(params.emergency_voting_duration_secs, 86400);
        assert_eq!(params.emergency_quorum_bps, 9500);
        assert_eq!(params.emergency_supermajority_bps, 9500);
        assert_eq!(params.challenge_stake_amount, 1000 * BRN_UNIT);
        assert_eq!(params.challenge_reward_cap, 2000 * TRST_UNIT);
        assert_eq!(params.bootstrap_exit_threshold, 50);
    }

    #[test]
    fn testing_overrides_do_not_change_live_defaults() {
        let dev = ProtocolParams::devnet_defaults();
        let test = ProtocolParams::testnet_defaults();
        assert_eq!(dev.trst_expiry_secs, 2_207_520_000);
        assert_eq!(test.trst_expiry_secs, 2_207_520_000);
        assert_eq!(dev.min_work_difficulty, 0xffff_f000_0000_0000);
        assert_eq!(dev.governance_proposal_cost, 100 * BRN_UNIT);
        assert_eq!(dev.governance_exploration_duration_secs, 14 * 24 * 3600);
        assert_eq!(test.min_work_difficulty, 0xffff_f000_0000_0000);
        assert_eq!(test.governance_proposal_cost, 0);
        assert_ne!(
            test.params_hash(),
            ProtocolParams::burst_defaults().params_hash()
        );
    }
}
