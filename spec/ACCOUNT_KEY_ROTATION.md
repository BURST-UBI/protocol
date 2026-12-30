# Account key rotation: implementation boundary

Status: account authority is supported in standard builds on Live, Test and Dev.
Version 9 encoding remains unchanged. Version 10 introduces account authority;
all builds advertise version 10 support and require compatible peers. The former
`account-authority` and `experimental-account-authority` feature names remain
compatibility aliases, not activation requirements.

Validation covers replacement-key payments, merger provenance, certified
governance, scoped delegation, restart, fresh observer synchronization and
sparse authenticated snapshot recovery. Wallet SDK recovery tests cover the
stable account descriptor and encrypted replacement key. This is a fresh-network
protocol baseline. It does not rotate existing keys, execute creator handover,
change a deployment's network identity or publish a desktop-wallet release.

## Required behavior

An account owner may replace its signing authority while retaining the original
account identifier, account chain, BRN accrual and pause history, initial-grant
receipt, TRST holdings and provenance, pending receipts, merger graph references,
verification, stakes, governance history and representative selection. This is a
generic BURST feature, independent of any custodian, company, paid seat or creator
handover. Creator handover cannot rotate someone else's account key.

The old authority signs an exact rotation intent. The new authority proves
possession against that same intent. Bind both to the network genesis, account,
predecessor, prior authority generation and new public key. Confirmation, not an
RPC response or application flag, establishes the change. The old authority must
not authorize a successor after finalization, including after restart, history
pruning, snapshot installation or fresh synchronization. Recovery cannot retain
a hidden custodian override.

Replaying old signatures, substituting another destination key, signing a
different account, or changing the expected predecessor must not authorize the
rotation. A pending rotation can lose to a legitimate competing account action;
the client must reconcile finality and rebuild the intent before asking the user
to sign again. It must not silently reuse approval for a different intent.

## Account authority and device signing are separate

`ledger/src/state_block.rs` implements `ChangeSigner` as device-grant continuity.
It does not change the public key that authenticates the account. Do not relabel
this operation as private-key revocation or build a custody-release UI on it.

Account admission, payment transitions, governance content and fork replay now
use the block's versioned account authority and predecessor continuity. The
version-10 format is accepted on Live as well as Dev/Test. Snapshot recovery
retains the authority in authenticated account state. Scoped delegation binds the stable owner, current authority generation and recipient.

Representative wire votes and checkpoint certificates continue to use their
separate node identity. Test networks must give each representative identity a
single durable signing journal; observer nodes must not reuse its signing key.

The SDK can explicitly bind the new key to the stable account and its confirmed
authority. `AccountRecovery` retains that association in a signed descriptor and encrypted
keystore. `AccountDescriptor::connect` checks the pinned genesis and current
confirmed authority before binding a client. Importing a raw new key alone
derives a different account. Wallet applications must support this descriptor;
legacy desktop keystore import is not a compatible recovery path.

## Required protocol changes

Use versioned, consensus-authenticated account authority state. Separate stable
account identity from the active public key. Keep prior authority generations
available where historical proof validation needs them. Historical signatures
remain valid under their historical authority; consulting only today's key is
incorrect. No mutable application database may decide protocol authority.

Account blocks, proposal content and verifier operations use account authority.
Scoped grants carry a versioned authority binding without changing legacy grant
encoding. Revocations use the same authority generation as their containing
block. Incoming grants identify the stable recipient separately from its active
encryption key. Existing grants encrypted to a retired recipient key need a new
grant or a previously retained secondary secret; root rotation cannot reencrypt
old ciphertext. Existing explicit delegation rights are not implicitly revoked.

Representative node identities are a separate role: a wallet delegates human
weight to a node identity, whose public key authenticates wire votes and checkpoint
certificates. Account-key rotation preserves that delegation choice. It does not
replace a representative node identity or reinterpret historical checkpoint
signatures through the account's latest key. A user who also operates a node must
select a new representative identity separately when retiring that node key.
The old node identity retains only weight still delegated to it; it gains no
authority to spend or author governance actions for a rotated account. Pinned
bootstrap creator authority is also separate and ends through creator handover.

The peer handshake authenticates the supported block version and rejects peers
that do not advertise the same version. This release establishes version 10 as
the baseline for fresh networks; it does not supply an in-place activation
procedure for a pre-existing version-9 network. RPC compatibility alone does not
establish consensus compatibility. Genesis and unrotated version-9 blocks retain
their original encoding; rotation moves an account to version-10 authority.

## Custody integration

The user's device generates and retains the new private key. The custodian sees
only its public key and possession proof. Require fresh user authentication,
recovery preparation and explicit approval of the account and exact intent.
Never transmit the new private key to the custody signer or application API.

Journal the claim through prepared, submitted, confirmed and independently
controlled states. A timeout is not failure or success: reconcile the exact
transaction. Disable custodial signing after confirmed rotation and reject stale
queued jobs. A database marker cannot replace protocol revocation. Keep the
wallet linked to the existing application identity; do not provision a new
wallet, transfer balances or award a second initial grant.

After claiming, all supported account actions must be authored by the user's
wallet, including burn, receive, transfer, merge and governance. Automatic server
work cannot continue signing with the old key. Define explicit, revocable scoped
authority separately if background signing is later required. A lost user key
must not cause the application to silently restore custody.

## Validation and activation

| Boundary | Validated behavior |
| --- | --- |
| Ledger authority | Exact intent and new-key possession; unchanged economic state; old-key and stale-generation rejection |
| Network | Receive, burn, merge provenance, transfer, governance activation, restart and fresh observer sync with the replacement key |
| Scoped governance | Rotated owner grants/revocations and grants encrypted to a rotated recipient; stable identities retained |
| Snapshot | Authenticated compact state, absent original rotation body, restart and replacement-key payment |
| Recovery | Signed stable-account descriptor, encrypted keystore, wrong-password and metadata-change rejection |
| Release policy | Standard builds support authority; valid rotation is admitted on Live and incompatible peer versions are rejected |

The focused tests live in `ledger/src/account_authority/tests.rs`,
`governance/src/signing_delegation/authority.rs`,
`wallet_core/src/account_recovery.rs` and `node/tests/network/governance.rs`.
The snapshot scenario consumes the retained artifact emitted by the rotation
journey through `BURST_ROTATION_SNAPSHOT_INPUT` and runs explicitly with
`--ignored --exact`. Rotation network tests require `experimental-testnet`.
Genesis parameters must come
from the exported ledger; `NodeConfig` intentionally does not serialize them.

Before expensive validation, follow `VALIDATION_WORKFLOW.md`, record exact
source inputs and use the existing limited runner and receipt tool. Custodian
integration and wallet packaging require their own end-to-end qualification.
Account authority does not require `experimental-testnet`. That feature is still
used by integration fixtures exercising separately gated governance operations.
Upgrading a private Test deployment does not change its network identity to Live.
A Live deployment must use its intended genesis, production signing configuration
and supported wallet recovery flow; no creator handover is performed by upgrade.
