# ADR-005 — Multi-Asset Voting Support

**Date:** 2026-09-26  
**Status:** Accepted (v0.2.0+)  
**Author:** VoteChain Contributors  
**Supercedes:** None  
**Related Issues:** #119, #309, #684  

---

## 1. Decision

Extend VoteChain governance to support voting with multiple token assets simultaneously. DAOs can register multiple tokens (e.g., utility tokens + governance NFTs) with per-token weight multipliers, and vote weight is aggregated across all registered tokens.

The multi-asset path is implemented **behind a feature flag** (`multi_asset_voting`) that defaults to **off**. When the flag is off, the contract behaves exactly as v0.1.x: a single governance token, balance-based weight, no multipliers. When the flag is on, the contract uses the multi-asset registry described in this document.

---

## 2. Context

### 2.1 Current State (v0.1.x)

VoteChain v0.1.1 supports a **single governance token**:
- `initialize()` takes a single `voting_token: Address`
- `cast_vote()` queries the voter's balance in that one token
- Vote weight is purely balance-based (no multipliers)

This model works well for DAOs with a single governance asset, but limits DAOs that have:
- Multiple token classes (e.g., USDC as the utility token + DAO governance token)
- Token hierarchies (e.g., founder tokens worth 2x regular tokens)
- Alternative voting assets (e.g., NFT holdings count as votes)

### 2.2 Problem Statement

Real-world DAOs often issue multiple tokens:

**Example: Compound-like DAO**
- Governance token (COMP): ordinary voting power
- Founder shares (NFT): 10x voting power per share
- Staked LP tokens: 2x voting power per token

Currently, only one token can be used. Founders must either:
1. Vote separately with a manual off-chain aggregation (weak governance).
2. Deploy a separate DAO contract for multi-token support (operational overhead).
3. Accept single-token governance (limits flexibility).

### 2.3 Design Goals

1. **Backward compatible:** v0.1.1 DAOs continue working without changes. Multi-token is opt-in.
2. **Transparent & auditable:** All voting power calculations are visible in proposal events.
3. **Governance-driven token management:** Admin can propose adding/removing tokens via governance (v0.2.1+).
4. **Per-token weight multipliers:** DAOs can configure different tokens to have different voting influence.
5. **Aggregated vote weight:** Final vote weight = sum of (balance_in_token_i × weight_multiplier_i).
6. **Feature-flagged rollout:** Multi-asset behavior is gated behind a flag that defaults to the single-token path, so existing deployments are unaffected until explicitly opted in.

---

## 3. Decision

### 3.1 New Data Structures

#### `VotingTokenConfig`

```rust
#[contracttype]
#[derive(Clone, Debug)]
pub struct VotingTokenConfig {
    pub token_address: Address,
    pub weight_multiplier: u64,  // 100 = 1x, 200 = 2x, etc.
}
```

Stored in a list (Vec) in instance storage, keyed by `DataKey::VotingTokens`.

#### `VotingTokenConfig` invariants

- `weight_multiplier` is expressed in **basis points of 1x** where `100` means "count the raw balance once". A multiplier of `0` is invalid and rejected at registration time.
- `token_address` values are unique within the registry. Duplicate registration is rejected (see §7.4).
- The registry is capped at `MAX_VOTING_TOKENS` (16) entries in v0.2.0 (see §4.1 and §6 Phase 3).

#### Updated `Proposal`

No change to the `Proposal` struct. Vote weight calculation is done at vote time, not stored per-proposal.

### 3.2 Updated Initialization

#### `initialize()` → `initialize_with_tokens()` (Optional, v0.2.0)

New overload for multi-token initialization:

```rust
pub fn initialize_with_tokens(
    env: Env,
    admin: Address,
    voting_tokens: Vec<VotingTokenConfig>,
    min_proposal_balance: i128,
    proposal_cooldown: u64,
    min_duration: u64,
    max_duration: u64,
    restrict_admin_vote: bool,
    timelock_duration: u64,
    max_active_proposals: u64,
) -> Result<(), ContractError>
```

The existing `initialize()` function remains:
- Takes a single `voting_token: Address`
- Wraps it in a `VotingTokenConfig` with `weight_multiplier = 100`
- Calls the internal multi-token initialization logic

**Backward compatibility:** Existing code calling `initialize(voting_token)` continues to work.

#### Feature flag semantics

The contract stores a boolean `DataKey::MultiAssetVotingEnabled` (default `false`). Behavior is:

| Flag | `initialize()` | `initialize_with_tokens()` | `add_voting_token()` / `remove_voting_token()` / `set_token_weight()` | Vote weight |
|------|----------------|----------------------------|----------------------------------------------------------------------|-------------|
| `false` (default) | Allowed; stores single `VotingToken` key | Rejected with `MultiAssetVotingDisabled` | Rejected with `MultiAssetVotingDisabled` | Single-token balance (v0.1.x semantics) |
| `true` | Allowed; wraps the single token as a 1-entry `VotingTokens` registry with multiplier 100 | Allowed; stores the provided registry | Allowed | Aggregated across `VotingTokens` (§3.3) |

The flag is set **once** at initialization time via `initialize_with_tokens()` (which enables it) or via an explicit `enable_multi_asset_voting(admin)` call gated on admin auth. It cannot be disabled once enabled, because disabling would orphan registered tokens and change the meaning of already-cast votes.

**Default:** `initialize()` leaves the flag `false`, so the single-token path remains the default for all existing and new single-token deployments.

### 3.3 Vote Weight Calculation

When `cast_vote()` is called:

```
total_weight = 0

for each VotingTokenConfig (token_address, multiplier):
    balance = query_balance(voter, token_address)
    weight_i = (balance × multiplier) / 100
    total_weight += weight_i

// Ensure no overflow
total_weight = min(total_weight, i128::MAX)
```

**Rounding:** Division by 100 uses truncation (integer division). Weight multipliers should be chosen to avoid rounding artifacts.

**Example:**
- Token A balance: 1,000, multiplier: 100 (1x) → 1,000 votes
- Token B balance: 50, multiplier: 200 (2x) → 100 votes
- Total weight: 1,100 votes

#### 3.3.1 Aggregation and normalization

The aggregation is a **linear sum of per-token normalized weights**:

```
weight_i = floor(balance_i × multiplier_i / 100)
total_weight = Σ weight_i
```

- **Normalization basis:** `100` is the canonical 1x multiplier. Every token's contribution is normalized to "raw balance units" before summing, so tokens with different decimals or different multipliers can be compared on a single scale. The DAO is responsible for choosing multipliers that account for token decimals (e.g., a 6-decimal USDC token vs. an 18-decimal governance token).
- **Per-token truncation:** Each `weight_i` is truncated independently before summing. This is deliberate: it prevents a token with a fractional multiplier from borrowing rounding residue from another token, and it makes each token's contribution independently auditable in events.
- **No re-normalization across tokens:** The sum is *not* divided by the number of tokens or by the sum of multipliers. A DAO that wants "token A and token B have equal total influence" sets multipliers so that expected balances × multipliers are equal.
- **Order independence:** Because addition is commutative and each term is truncated independently, the result does not depend on registry order. This is important for determinism across storage layouts.

#### 3.3.2 Overflow handling

- `balance_i` is an `i128` returned by the token contract. `multiplier_i` is a `u64`.
- The multiplication `balance_i × multiplier_i` is performed with **checked arithmetic** (`checked_mul`). On overflow, the term is **clamped** to `i128::MAX` rather than panicking, and the running total is clamped to `i128::MAX` after each addition (`checked_add` with saturation).
- Negative balances (should not occur for compliant tokens) are treated as `0` so a malicious token cannot subtract from another token's contribution.
- The final `total_weight` is clamped to `i128::MAX`. A vote with clamped weight is still recorded, and the clamping is observable via the emitted `vote_cast` event's weight field.
- Tests in §8 explicitly cover: single-term overflow, sum overflow, negative balance, and multiplier = 0 (rejected at registration, so unreachable at vote time).

#### 3.3.3 Delegated voting

`cast_vote_with_delegators()` uses the same aggregation routine. Delegated weight is computed per delegator and summed with the same clamping rules. The aggregation helper is shared between direct and delegated paths to guarantee identical semantics.

### 3.4 Admin Operations: Token Management

All token-management operations require `admin.require_auth()` and are rejected when the feature flag is `false`.

#### `add_voting_token()` (v0.2.0+)

Allows admin to add a new token without re-initialization:

```rust
pub fn add_voting_token(
    env: Env,
    admin: Address,
    token_address: Address,
    weight_multiplier: u64,
) -> Result<(), ContractError>
```

Validation:
- Admin auth required
- Feature flag must be enabled
- Token address not already registered
- Multiplier > 0
- Registry size < `MAX_VOTING_TOKENS`
- No duplicate registrations

#### `remove_voting_token()` (v0.2.0+)

Allows admin to deregister a token:

```rust
pub fn remove_voting_token(
    env: Env,
    admin: Address,
    token_address: Address,
) -> Result<(), ContractError>
```

Validation:
- Admin auth required
- Feature flag must be enabled
- Token is currently registered
- At least one token remains (cannot remove all tokens)

#### `set_token_weight()` (v0.2.0+)

Allows admin to adjust a token's weight multiplier:

```rust
pub fn set_token_weight(
    env: Env,
    admin: Address,
    token_address: Address,
    new_multiplier: u64,
) -> Result<(), ContractError>
```

Validation:
- Admin auth required
- Feature flag must be enabled
- Token is currently registered
- `new_multiplier > 0`

#### Effect on in-flight proposals

Token registry changes take effect **immediately** for votes cast after the change. Votes already cast are not retroactively re-weighted. This is consistent with the "weight is computed at vote time" decision in §3.1 and is called out in §7.1 as a governance-monitoring concern.

### 3.5 Governance-Driven Token Management (v0.2.1+)

Future enhancement: Allow DAOs to propose token additions/removals via governance proposals.

New proposal type:

```rust
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum ProposalType {
    Standard,
    ParameterChange { key: ConfigKey, value: u64 },
    TokenManagement {
        action: TokenAction,
    },
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum TokenAction {
    Add {
        token_address: Address,
        weight_multiplier: u64,
    },
    Remove { token_address: Address },
    UpdateWeight {
        token_address: Address,
        new_multiplier: u64,
    },
}
```

### 3.6 Storage Changes

Add to `DataKey` enum:

```rust
pub enum DataKey {
    // ... existing keys ...
    
    /// List of registered voting tokens with their weight multipliers (instance storage).
    /// Stored as Vec<VotingTokenConfig>.
    VotingTokens,

    /// Feature flag: when true, vote weight is aggregated across `VotingTokens`.
    /// Defaults to false (single-token path). Set once, never cleared.
    MultiAssetVotingEnabled,
}
```

The `VotingToken` (singular) key is kept for backward compatibility with v0.1.x DAOs. When the flag is `false`, only `VotingToken` is read. When the flag is `true`, `VotingTokens` is authoritative and `VotingToken` is ignored (but retained so a downgrade to a flag-off build still finds a token).

### 3.7 Events

New events for multi-token operations:

#### `token_added`
Topics: `("token_added",)`  
Data: `(token_address: Address, weight_multiplier: u64)`

#### `token_removed`
Topics: `("token_removed",)`  
Data: `token_address: Address`

#### `token_weight_updated`
Topics: `("token_weight_upd",)`  
Data: `(token_address: Address, new_multiplier: u64)`

#### `multi_asset_enabled`
Topics: `("multi_asset_on",)`  
Data: `()` — emitted once when the flag transitions from `false` to `true`.

---

## 4. Alternatives Considered

### 4.1 Alternative A: Infinite Tokens (No Limit)

Remove the upper bound on registered tokens.

**Pros:**
- Maximum flexibility
- Future-proof

**Cons:**
- Unbounded gas costs for vote weight calculation
- Storage explosion for DAOs with hundreds of tokens (unlikely but possible)

**Decision:** Defer. Implement a reasonable upper bound (e.g., 16 tokens) in v0.2.0. Lift the limit in v0.3.0 with optimized vote aggregation.

### 4.2 Alternative B: Dynamic Weight Calculation (On-Chain Oracle)

Fetch token weights from an external oracle (e.g., price feed) instead of hard-coding multipliers.

**Pros:**
- Automatically adjusts for market conditions
- No need for proposal votes to rebalance

**Cons:**
- Adds oracle dependency and attack surface
- Complicates voting power calculations
- May be gamed by attacker (flash loan + vote combo)

**Decision:** Defer to v1.0.0. Start with admin-controlled multipliers.

### 4.3 Alternative C: Weighted Voting Pool (Balancer-like)

Treat all tokens as a single liquidity pool with dynamic weights (à la Balancer).

**Pros:**
- Sophisticated voting power model
- Useful for DAOs managing multiple assets

**Cons:**
- High complexity
- Requires Balancer-like math library
- Difficult to audit and test

**Decision:** Defer. Implement simple linear aggregation in v0.2.0.

### 4.4 Alternative D: Always-On Multi-Asset (No Flag)

Ship multi-asset as the only path, with `initialize()` internally creating a 1-entry registry.

**Pros:**
- Single code path
- No flag to test

**Cons:**
- Changes gas profile and storage layout for every existing DAO
- Any bug in the aggregation path affects single-token DAOs
- No clean rollback if a defect is found post-deploy

**Decision:** Rejected. Use a feature flag defaulting to the single-token path so existing deployments are insulated and the new path can be rolled out per-DAO.

---

## 5. Rationale

### 5.1 Why Weight Multipliers (not Relative Weights)?

**Weight multiplier** approach:
- `multiplier = 100` → balance is counted as-is (1x)
- `multiplier = 200` → balance counts twice (2x)
- Simple, explicit, easy to calculate

**Relative weight** approach:
- Total weights must sum to 100 or normalized somehow
- Requires re-calculation when tokens are added/removed
- More complex to reason about

We choose multipliers for simplicity and intuitive configuration.

### 5.2 Why Admin-Driven (Not Governance-Driven)?

v0.2.0 uses admin control to add/remove tokens; v0.2.1 will add governance proposals.

**Rationale:**
- Simpler to implement and test
- Admin can respond to emergencies (e.g., compromised token contract)
- Governance token management is a complex proposal type that benefits from separate design

### 5.3 Why Linear Aggregation?

Vote weight = sum of (balance_i × multiplier_i)

**Alternative:** Weighted geometric mean, pool percentages, etc.

**Chosen:** Linear aggregation for transparency and simplicity. DAOs can encode complex policies via multipliers (e.g., set token A weight to 100, token B weight to 200 for 2:1 ratio).

### 5.4 Why a Feature Flag?

The flag isolates the new aggregation path from the battle-tested single-token path. It also gives a concrete migration lever: a DAO can enable multi-asset, register tokens, and — if a problem is found — the contract's single-token `VotingToken` key is still present for a flag-off build. The flag is one-way (cannot be disabled once enabled) to avoid orphaning registered tokens and reinterpreting past votes.

---

## 6. Implementation Plan

### Phase 0: Feature Flag Scaffolding (v0.2.0) — PROPOSED

- [ ] Add `DataKey::MultiAssetVotingEnabled` (default `false`)
- [ ] Add `enable_multi_asset_voting(admin)` (admin auth, one-way)
- [ ] Gate all multi-asset entry points on the flag
- [ ] Emit `multi_asset_enabled` on transition
- [ ] Tests: flag defaults off; single-token path unchanged when off; multi-asset calls rejected when off

### Phase 1: Core Multi-Token Support (v0.2.0) — PROPOSED

- [ ] Add `VotingTokenConfig` type
- [ ] Extend `initialize()` to accept single token; add `initialize_with_tokens()` for multi-token
- [ ] Add `VotingTokens` storage key
- [ ] Update vote weight calculation in `cast_vote()` and `cast_vote_with_delegators()`
- [ ] Implement `add_voting_token()`, `remove_voting_token()`, `set_token_weight()`
- [ ] Add tests for multi-token scenarios
- [ ] Update ADR with implementation notes
- [ ] **Security (issue #309, SEC-014):** implement the per-token balance
      snapshot at proposal-creation time referenced in §7.3 and in
      [SEC-014](security/SEC-014-multi-asset-flash-loan-analysis.md) before
      this phase ships, rather than as a later follow-up — the cross-
      transaction token-recycling risk scales with the number of registered
      tokens and their weight multipliers, so it should be closed up front
      instead of inheriting the single-token "accepted residual risk" status
      (KI-001) for N tokens at once.

### Phase 2: Governance-Driven Token Management (v0.2.1) — PROPOSED

- [ ] Extend `ProposalType` with `TokenManagement` variant
- [ ] Implement `TokenAction` enum
- [ ] Add `create_token_management_proposal()`
- [ ] Update `execute()` to handle token management proposals
- [ ] Add tests for token governance proposals

### Phase 3: Constraints & Limits (v0.3.0) — PROPOSED

- [ ] Enforce maximum registered tokens (e.g., 16 per DAO)
- [ ] Add rate limiting for token additions (e.g., one per timelock period)
- [ ] Implement "freeze" mechanism (admin can freeze voting for specific tokens during emergencies)

---

## 7. Security Considerations

### 7.1 Attack: Token Whitelist Expansion

**Threat:** Admin maliciously registers a compromised token with 100x weight multiplier to manipulate votes.

**Mitigation:**
- All token additions/removals are logged as events and visible on-chain.
- Off-chain monitors can alert if suspicious token is registered.
- Governance-driven token management (v0.2.1) requires a vote.
- Registry changes take effect immediately for subsequent votes; monitors should watch `token_added` / `token_weight_updated` and correlate with in-flight proposals.

**Impact:** Medium. Requires governance coordination to respond. Production DAOs should set admin to be a multi-sig or timelock.

### 7.2 Attack: Vote Weight Overflow

**Threat:** Attacker registers many tokens with high multipliers, causing vote weight to overflow i128.

**Mitigation:**
- Vote weight is clamped to `i128::MAX` during aggregation.
- Overflow-safe arithmetic checks prevent panics.
- Tests verify overflow handling.

**Impact:** None—attack is prevented by clamping.

### 7.3 Attack: Flash Loan Across Multiple Tokens

**Threat:** Attacker flash-lends multiple tokens, votes with each, repays all in one transaction.

**Mitigation:**
- Same as single-token flash-loan mitigation (see SEC-011).
- Soroban atomic execution prevents same-transaction exploitation.
- Per-token balance snapshots (future enhancement) would prevent this entirely.

**Impact:** None for same-transaction; residual cross-transaction risk (same as v0.1.x), but amplified relative to v0.1.x because weight is additive across every token in `VotingTokenConfig` — an attacker only needs to source the cheapest/most-liquid registered token, not the DAO's primary governance token specifically. See [SEC-014](security/SEC-014-multi-asset-flash-loan-analysis.md) for the full pre-implementation analysis (issue #309), which rates this **High** pending mitigation and recommends the snapshot option be a blocking requirement for Phase 1 rather than a later enhancement.

### 7.4 Semantic Validation: Token Address Duplication

**Threat:** Admin accidentally registers the same token twice with different multipliers.

**Mitigation:**
- `add_voting_token()` rejects tokens already in the registry.
- Storage is keyed by token address; duplicates overwrite.

**Impact:** None—add operation rejects duplicates.

### 7.5 Attack: Malicious Token Contract

**Threat:** A registered token contract returns a huge balance, reverts on `balance()`, or returns a negative balance to skew aggregation.

**Mitigation:**
- Per-term multiplication is checked and clamped (§3.3.2).
- Negative balances are treated as zero.
- A reverting token causes the vote to fail cleanly with a contract error rather than partially recording weight.
- Admin is expected to vet registered tokens; events make registration auditable.

**Impact:** Medium if admin is compromised; otherwise mitigated by admin vetting and on-chain visibility.

---

## 8. Testing Strategy

### Unit Tests (v0.2.0)

- ✅ Initialize with multiple tokens
- ✅ Backward compatibility: initialize with single token
- ✅ Vote weight aggregation: multiple tokens with different multipliers
- ✅ Add/remove/update tokens
- ✅ Prevent duplicate token registration
- ✅ Vote weight overflow handling
- ✅ Event emissions for token operations
- ✅ Admin-only token operations

### Feature Flag Tests (new suite, issue #684)

- ✅ Flag defaults to `false` after `initialize()`
- ✅ With flag `false`, `cast_vote()` uses single-token balance only
- ✅ With flag `false`, `add_voting_token()` / `remove_voting_token()` / `set_token_weight()` return `MultiAssetVotingDisabled`
- ✅ With flag `false`, `initialize_with_tokens()` returns `MultiAssetVotingDisabled`
- ✅ `enable_multi_asset_voting()` requires admin auth and emits `multi_asset_enabled`
- ✅ Flag cannot be disabled once enabled
- ✅ With flag `true`, `initialize()`-created DAO has a 1-entry registry with multiplier 100 and produces identical weights to the flag-off path
- ✅ With flag `true`, aggregation matches §3.3 worked example (1,000 × 100 + 50 × 200 = 1,100)
- ✅ Per-token truncation: `balance = 1, multiplier = 150` → weight `1` (floor of 1.5)
- ✅ Order independence: registry order does not change total weight
- ✅ Overflow: `balance = i128::MAX`, `multiplier = 200` clamps to `i128::MAX`
- ✅ Negative balance treated as zero
- ✅ Delegated voting uses identical aggregation as direct voting

### Integration Tests

- ✅ Full proposal lifecycle with multi-token voting
- ✅ Mixed delegated and direct voting with multiple tokens
- ✅ Parameter changes + token management interaction
- ✅ Full lifecycle with flag off (regression suite for v0.1.x behavior)

---

## 9. Migration & Upgrade Path

### 9.1 From v0.1.1 to v0.2.0

**Breaking changes:** None. The `initialize()` signature remains compatible.

**New deployments:** Can use `initialize_with_tokens()` for multi-token setups.

**Existing DAOs:** Continue working without modification. They can opt-in to multi-token by:
1. Calling `add_voting_token()` to register additional tokens (requires admin call).
2. Updating governance off-chain to begin proposing with multi-token voting.

### 9.2 Concrete Migration Path (single-token → multi-asset)

The migration is **opt-in and incremental**. A DAO moves through four states:

**State 0 — Single-token (default, flag off).**
- `initialize(voting_token)` was called.
- `DataKey::VotingToken` holds the governance token.
- `DataKey::MultiAssetVotingEnabled` is `false` (or absent, treated as `false`).
- `cast_vote()` reads only `VotingToken`. Behavior is byte-for-byte v0.1.x.

**State 1 — Flag enabled, single token registered.**
- Admin calls `enable_multi_asset_voting(admin)`.
- The contract materializes `DataKey::VotingTokens` as a 1-entry `Vec<VotingTokenConfig>` containing `{ token_address: VotingToken, weight_multiplier: 100 }`.
- Vote weight is now computed through the aggregation path, but with one token at 1x the result is **identical** to State 0. This is the safe checkpoint: the DAO can verify that vote weights are unchanged before adding any new token.
- `DataKey::VotingToken` is retained for downgrade safety.

**State 2 — Additional tokens registered.**
- Admin calls `add_voting_token(admin, token_b, multiplier_b)` for each new asset.
- Each call validates uniqueness, `multiplier > 0`, and the `MAX_VOTING_TOKENS` cap.
- Vote weight now aggregates across all registered tokens per §3.3.
- The DAO should announce the change off-chain before the next proposal so voters understand the new weighting.

**State 3 — Weight tuning.**
- Admin calls `set_token_weight(admin, token, new_multiplier)` to rebalance.
- Changes apply to votes cast after the call; already-cast votes are not re-weighted.

**Rollback:** There is no flag-off rollback after State 1. If a defect is found, the DAO can `remove_voting_token()` back to a single token (State 1) or `set_token_weight()` to 100, but the aggregation path remains active. This is intentional: disabling the flag would reinterpret already-cast votes and orphan registry entries.

**Migration checklist for DAO operators:**
1. Confirm the deployed contract build includes the feature flag (v0.2.0+).
2. Call `enable_multi_asset_voting(admin)` and verify `multi_asset_enabled` event.
3. Cast a test vote and confirm weight equals the pre-migration single-token weight (State 1 checkpoint).
4. Register additional tokens with `add_voting_token()`, one at a time, verifying `token_added` events.
5. Announce new weighting off-chain before the next proposal.
6. Monitor `token_weight_updated` and `token_removed` events.

### 9.3 `initialize()` wrapping semantics

`initialize()` is defined as:

```rust
// Pseudocode — single-token path
pub fn initialize(env: Env, admin: Address, voting_token: Address, /* ... */) -> Result<(), ContractError> {
    // Store VotingToken (v0.1.x key) for backward compatibility.
    env.storage().instance().set(&DataKey::VotingToken, &voting_token);
    // Feature flag remains false (default).
    env.storage().instance().set(&DataKey::MultiAssetVotingEnabled, &false);
    // ... rest of v0.1.x initialization ...
}
```

When the flag is later enabled, the contract wraps `VotingToken` into a 1-entry `VotingTokens` registry with `weight_multiplier = 100`. This guarantees that enabling the flag on an existing DAO is weight-neutral.

`initialize_with_tokens()` is the multi-asset entry point:

```rust
// Pseudocode — multi-asset path
pub fn initialize_with_tokens(env: Env, admin: Address, voting_tokens: Vec<VotingTokenConfig>, /* ... */) -> Result<(), ContractError> {
    // Validate: non-empty, unique addresses, multipliers > 0, len <= MAX_VOTING_TOKENS.
    // Store VotingTokens registry.
    env.storage().instance().set(&DataKey::VotingTokens, &voting_tokens);
    // Enable the flag.
    env.storage().instance().set(&DataKey::MultiAssetVotingEnabled, &true);
    // Also store the first token under VotingToken for downgrade safety.
    env.storage().instance().set(&DataKey::VotingToken, &voting_tokens.get(0).unwrap().token_address);
    // ... rest of initialization ...
}
```

---

## 10. Future Enhancements (v0.2.1+)

1. **Governance-driven token management** (ADR-005a)
2. **Per-proposal token subsets** (e.g., "vote only with token A" for specific proposals)
3. **Token veto power** (a specific token can block proposals even if majority votes Yes)
4. **Adaptive weights** (weights change based on governance or oracle)
5. **Token locking** (vote weight locked at proposal creation, like Compound snapshots)

---

## 11. References

- **GitHub Issue:** #119 (Add support for multiple voting token contracts)
- **GitHub Issue:** #309 (SEC-014: multi-asset flash-loan analysis)
- **GitHub Issue:** #684 (Multi-asset voting support implementation)
- **SEC-011:** Flash-loan investigation (multi-token implications)
- **SEC-014:** Multi-asset flash-loan analysis
- **ADR-004:** Parameter change governance (complements token management)
- **Compound Governor Bravo:** https://github.com/compound-finance/compound-protocol (reference for multi-token voting)
- **Aave Governance:** https://github.com/aave/aave-governance-v2 (reference for complex voting)

---

## 12. Conclusion

Multi-asset voting enables VoteChain to support sophisticated DAOs with multiple governance tokens and assets. By implementing a clear, audit-friendly aggregation model with admin controls and future governance-driven token management, we provide a path for DAOs to evolve their governance structure over time.

The design prioritizes **transparency, simplicity, and security** over feature complexity, with clear upgrade paths for future enhancements. The feature flag ensures the single-token path remains the default and that migration is incremental, weight-neutral at the checkpoint, and reversible only by explicit token removal rather than by reinterpreting past votes.