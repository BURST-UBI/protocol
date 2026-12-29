# Creator-signed bootstrap handover

A new network can select `creator_handover_required = true` in its node TOML
configuration. This genesis policy keeps creator verification available regardless
of the verified population. All peers must use the same genesis parameters and
protocol version. The default remains population-based bootstrap.

On a manual-handover network, the pinned, verified genesis creator signs a
`GovernanceProposal` containing `CreatorBootstrapEnabled = 0`. Wallet clients can
use `NodeClient::complete_bootstrap_signed`. No community ballot is required for
this specific action. The proposal waits for the governance propagation buffer
and then the existing certified governance activation path finalizes it.

Submission is not finalization. Check the confirmed `bootstrap_status` response:
`exit_policy` is `creator_signed`, and `active` becomes false after activation.
Before retirement, `threshold` is null because there is no population cutoff.

The persisted bootstrap phase changes permanently to complete. Restarting,
lowering the population, or changing configuration cannot restore the authority.
Community proposals cannot change the genesis policy or re-enable bootstrap.
Creator-only bootstrap veto and epoch privileges retire with verification.
Existing verified accounts retain their status; ordinary verification and
governance continue under their existing rules.

The separate `initial_verified_brn` parameter defaults to 100 BRN in raw units.
Ordinary community governance can change it, including to zero. The amount is
fixed in each wallet at first verification; later parameter changes and
re-verification do not award another grant or change an existing grant. Both
creator verification and ordinary verification use this rule. Genesis receives
the initial configured grant too. Application accounting remains separate.

These features change serialized parameters and BRN wallet records and
therefore requires updated peers and a matching genesis. It is not an in-place
configuration change for an existing chain.

Never use the handover helper merely to test connectivity against a production
creator wallet. Qualification must use an isolated network and test keys.

Certified governance remains subject to BURST's existing release gates. The
isolated Dev/Test validation uses the explicit `experimental-testnet` feature;
this policy does not enable gated features on Live or bypass consensus finality.

## Isolated private creator node

For an intentional one-node private Test launch, set
`isolated_creator_bootstrap = true` in the node TOML. This is default-off local
operator policy, not a consensus parameter or a claim that peers confirmed
freshness. The node must be built with `private-testnet`, hold the pinned creator
representative key, and have every unit of voting weight delegated to that
creator. Manual bootstrap must still be active, with no connected peers and no
reported catch-up or conflicting-peer state. Only then may RPC report `local`
signing readiness without a peer. Signature, clock, ledger and finality checks
remain unchanged. Live networks cannot use this mode.

Handover or delegation of voting weight to other representatives disables this
exception. Bring independent nodes online before handing over; normal peer
readiness applies afterward. One node can serve many wallets, but one droplet
provides no independent-host availability or decentralization.

## Direct creator unverification

`NodeClient::unverify_signed(&creator_keys, &target)` submits a signed
`CreatorUnverify` account-chain block. While bootstrap is active, the pinned
creator can withdraw an existing wallet's verification without a challenge,
VRF selection, or verifier votes. The wallet becomes `Deactivated`: verified
rights and BRN accrual stop, while accumulated BRN, the original verification
grant, and existing TRST are preserved. This is not fraud revocation.

The signer must be the verified network creator. The operation binds the
reviewed target account head and cannot alter the creator's balances. A changed
head requires a new review/signature. Self-unverification, already inactive
wallets, and active challenges are rejected. An existing challenge must settle
its stakes before this separate action; this operation never cancels a panel.

Wait for block confirmation and its certified roster checkpoint before
reverification. The node creates that checkpoint automatically. Reverification
in the same payment epoch is rejected with a retry message. Afterwards the
existing creator endorsement path resumes accrual, retaining the original grant
and excluding the paused interval. After permanent handover, direct creator
unverification is rejected on live admission and historical replay; ordinary
protocol challenges remain the community mechanism.

`CreatorUnverify` is appended to the block-kind registry. Updated nodes are
required to understand new blocks. This addition leaves existing block encodings,
configured genesis and existing balances intact; it does not require a ledger
reset. Paid-seat expiry automation is an application integration that must call
this signed action, not a protocol billing rule.
