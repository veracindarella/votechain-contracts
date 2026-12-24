// Copyright 2024 VoteChain Contributors
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! # Staking Module — Time-Weighted Voting Power (ve-token model)
//!
//! This module implements the scaffold for governance token staking with
//! time-weighted voting power, as specified in ADR-013.
//!
//! ## Design Overview
//!
//! Stakers lock their tokens for a chosen duration (0–365 days).  Their
//! effective voting power is multiplied by a linear factor that scales from
//! **1× at 0 days** up to **4× at 365 days**.  Staked tokens are frozen for
//! transfers until `locked_until` has passed.
//!
//! ## Multiplier Formula
//!
//! ```text
//! multiplier(days) = 1 + 3 * (days / 365)   (scaled by MULTIPLIER_PRECISION)
//! ```
//!
//! ## Status
//!
//! Implemented: [`stake`], [`unstake`], [`staked_voting_power`] and
//! [`transferable_balance`] are backed by persistent storage via the
//! `storage` module helpers.
//!
//! See: [ADR-013](../../../../docs/adr/ADR-013-ve-token-staking.md),
//!      [SEC-013](../../../../docs/security/SEC-013-staking-lock-bypass.md)

#![allow(dead_code)]

use crate::storage::{balance_of, get_stake_record, remove_stake_record, set_stake_record};
use crate::types::ContractError;
use soroban_sdk::{contracttype, Address, Env};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Maximum lock duration in days (365 days = 1 year).
pub const MAX_LOCK_DAYS: u64 = 365;

/// Seconds per day used for lock-period calculations.
pub const SECONDS_PER_DAY: u64 = 86_400;

/// Fixed-point precision factor for the voting-power multiplier.
///
/// All multiplier values are expressed as integers scaled by this factor so
/// that we can represent fractional multipliers (e.g., 2.5×) without
/// floating-point arithmetic.  A stored value of `25_000` with
/// `MULTIPLIER_PRECISION = 10_000` represents a 2.5× multiplier.
pub const MULTIPLIER_PRECISION: i128 = 10_000;

/// Minimum multiplier (1×), expressed in fixed-point units.
///
/// A staker who locks for 0 days receives no bonus — their raw balance is
/// used as-is.
pub const MIN_MULTIPLIER: i128 = 1 * MULTIPLIER_PRECISION; // 10_000

/// Maximum multiplier (4×), expressed in fixed-point units.
///
/// A staker who locks for the full `MAX_LOCK_DAYS` (365 days) receives a 4×
/// boost on their raw balance.
pub const MAX_MULTIPLIER: i128 = 4 * MULTIPLIER_PRECISION; // 40_000

// ---------------------------------------------------------------------------
// Data Structures
// ---------------------------------------------------------------------------

/// Immutable record of a single staking position.
///
/// Created when a holder calls [`stake`] and destroyed (or updated) when they
/// call [`unstake`].  Stored in persistent storage keyed by
/// `TokenDataKey::StakeRecord(staker)` (key variant to be added to
/// `types.rs`).
///
/// ## Invariants
///
/// - `amount > 0` — zero-amount stakes are rejected at entry.
/// - `lock_duration <= MAX_LOCK_DAYS * SECONDS_PER_DAY` — duration capped.
/// - `locked_until == env.ledger().timestamp() + lock_duration` at creation.
/// - Tokens represented by `amount` are removed from the transferable balance
///   and added back only once `locked_until` has passed.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct StakeRecord {
    /// The address that created this staking position.
    pub staker: Address,

    /// Number of tokens locked in this position.  Must be positive.
    pub amount: i128,

    /// Chosen lock duration in seconds (0 ≤ lock_duration ≤ 365 days in
    /// seconds).  This value is stored so that the multiplier can be
    /// re-derived from the record without reading the creation timestamp.
    pub lock_duration: u64,

    /// Absolute Unix timestamp (seconds since epoch) at which the lock
    /// expires.  Tokens cannot be transferred while
    /// `env.ledger().timestamp() < locked_until`.
    pub locked_until: u64,
}

// ---------------------------------------------------------------------------
// Multiplier Logic
// ---------------------------------------------------------------------------

/// Compute the voting-power multiplier for a given lock duration in **days**.
///
/// The multiplier scales linearly from [`MIN_MULTIPLIER`] (1×) at 0 days to
/// [`MAX_MULTIPLIER`] (4×) at [`MAX_LOCK_DAYS`] (365 days).  The return value
/// is a fixed-point integer scaled by [`MULTIPLIER_PRECISION`].
///
/// ## Formula
///
/// ```text
/// multiplier = MIN_MULTIPLIER + (MAX_MULTIPLIER - MIN_MULTIPLIER) * days / MAX_LOCK_DAYS
/// ```
///
/// ## Examples
///
/// | Lock duration | Return value | Effective multiplier |
/// |---------------|-------------|----------------------|
/// | 0 days        | 10_000      | 1.00×                |
/// | 91 days       | 17_493      | 1.75× (approx)       |
/// | 182 days      | 24_986      | 2.50× (approx)       |
/// | 365 days      | 40_000      | 4.00×                |
///
/// ## Clamping
///
/// If `lock_duration_days` exceeds [`MAX_LOCK_DAYS`], the return value is
/// clamped to [`MAX_MULTIPLIER`] to prevent integer overflow in callers.
///
/// # Arguments
///
/// * `lock_duration_days` — Lock duration in whole days (0–365).
///
/// # Returns
///
/// Fixed-point multiplier scaled by [`MULTIPLIER_PRECISION`].
pub fn voting_power_multiplier(lock_duration_days: u64) -> i128 {
    // Clamp to maximum lock period.
    let days = lock_duration_days.min(MAX_LOCK_DAYS);

    // Linear interpolation:
    //   multiplier = MIN + (MAX - MIN) * days / MAX_LOCK_DAYS
    //
    // All arithmetic is performed in i128 to avoid overflow when days and
    // MULTIPLIER_PRECISION are both large.
    let bonus = (MAX_MULTIPLIER - MIN_MULTIPLIER) * (days as i128) / (MAX_LOCK_DAYS as i128);
    MIN_MULTIPLIER + bonus
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Lock `amount` tokens for `lock_duration_seconds` seconds, minting a
/// [`StakeRecord`] and freezing the tokens against transfer.
///
/// ## Behaviour
///
/// 1. Require authorisation from `staker`.
/// 2. Validate that `amount > 0` and `lock_duration_seconds <=
///    MAX_LOCK_DAYS * SECONDS_PER_DAY`.
/// 3. Reject a second concurrent position for the same address.
/// 4. Check that `staker` has sufficient **transferable** balance (i.e.,
///    `balance - already_staked >= amount`).
/// 5. Write a [`StakeRecord`] to persistent storage with:
///    - `staker` = caller
///    - `amount` = amount
///    - `lock_duration` = lock_duration_seconds
///    - `locked_until` = `env.ledger().timestamp() + lock_duration_seconds`
///
/// The staked tokens remain part of the holder's balance but are excluded
/// from [`transferable_balance`] until `locked_until` has passed, which is
/// how `transfer` / `transfer_from` enforce the freeze.
///
/// ## Errors
///
/// - `InvalidAmount` — amount ≤ 0
/// - `InvalidLockDuration` — lock_duration_seconds > MAX_LOCK_DAYS * SECONDS_PER_DAY
/// - `InsufficientBalance` — staker does not have enough transferable tokens
/// - `AlreadyStaked` — staker already has an active stake position (single
///   position per address in v1; extend in a future milestone)
/// - `ArithmeticOverflow` — `timestamp + lock_duration_seconds` overflows
pub fn stake(
    env: &Env,
    staker: Address,
    amount: i128,
    lock_duration_seconds: u64,
) -> Result<(), ContractError> {
    staker.require_auth();

    if amount <= 0 {
        return Err(ContractError::InvalidAmount);
    }

    // SEC-013 §5: reject lock durations beyond the maximum before any
    // arithmetic is attempted, and use checked_add to prevent a silent
    // overflow/wrap of `locked_until`.
    let max_lock_seconds = MAX_LOCK_DAYS * SECONDS_PER_DAY;
    if lock_duration_seconds > max_lock_seconds {
        return Err(ContractError::InvalidLockDuration);
    }

    if get_stake_record(env, &staker).is_some() {
        return Err(ContractError::AlreadyStaked);
    }

    // SEC-013 §2: only the transferable (unstaked) portion of the balance may
    // be newly staked — this is always the full balance here since a staker
    // may not have a second concurrent position (checked above), but the
    // helper is reused for consistency with transfer/transfer_from.
    let balance = balance_of(env, &staker);
    if transferable_balance(env, &staker, balance) < amount {
        return Err(ContractError::InsufficientBalance);
    }

    let locked_until = env
        .ledger()
        .timestamp()
        .checked_add(lock_duration_seconds)
        .ok_or(ContractError::ArithmeticOverflow)?;

    set_stake_record(
        env,
        &staker,
        &StakeRecord {
            staker: staker.clone(),
            amount,
            lock_duration: lock_duration_seconds,
            locked_until,
        },
    );

    Ok(())
}

/// Release a staking position once the lock period has expired, restoring
/// the staked tokens to the transferable balance.
///
/// ## Behaviour
///
/// 1. Require authorisation from `staker`.
/// 2. Load the [`StakeRecord`] for `staker`; return `StakeNotFound` if absent.
/// 3. Assert that `env.ledger().timestamp() >= record.locked_until`; return
///    `StakeLocked` if the lock has not expired.
/// 4. Delete the [`StakeRecord`] from persistent storage, which restores
///    `record.amount` to the transferable balance (the tokens were never
///    removed from the holder's raw balance).
///
/// ## Errors
///
/// - `StakeNotFound` — no active stake position for `staker`
/// - `StakeLocked` — lock period has not yet expired
pub fn unstake(env: &Env, staker: Address) -> Result<(), ContractError> {
    staker.require_auth();

    let record = get_stake_record(env, &staker).ok_or(ContractError::StakeNotFound)?;

    // SEC-013 §5 / summary table: lock must have fully elapsed.
    if env.ledger().timestamp() < record.locked_until {
        return Err(ContractError::StakeLocked);
    }

    remove_stake_record(env, &staker);
    Ok(())
}

/// Return the effective voting power for `staker`, accounting for any active
/// staking position and the time-weighted multiplier.
///
/// ## Behaviour
///
/// 1. Load the raw token balance for `staker`.
/// 2. Attempt to load a [`StakeRecord`] for `staker`.
///    - If no record exists, return the raw balance (1× multiplier).
/// 3. Cap the staked amount at the current raw balance.
/// 4. Compute `lock_duration_days = record.lock_duration / SECONDS_PER_DAY`.
/// 5. Compute `multiplier = voting_power_multiplier(lock_duration_days)`.
/// 6. Return `staked * multiplier / MULTIPLIER_PRECISION + (raw - staked)`.
///
/// ## Note on Non-Staked Balance
///
/// Only the staked portion of the balance receives the multiplier boost.  Any
/// tokens held outside a staking position contribute their raw balance (1×)
/// as before.  This preserves backwards compatibility for non-stakers.
///
/// ## Note on Boost Decay
///
/// The multiplier is derived from the *chosen* lock duration stored on the
/// record, so the boost is fixed for the life of the position and is released
/// entirely once the lock expires and the position is unstaked.
///
/// # Arguments
///
/// * `staker` — Address to query.
///
/// # Returns
///
/// Effective voting power as an `i128`.  Returns `0` if the address has no
/// balance and no stake.
pub fn staked_voting_power(env: &Env, staker: Address) -> i128 {
    let raw_balance = balance_of(env, &staker);

    // SEC-013 §4: no balance means no voting power, regardless of any
    // (necessarily stale) stake record.
    if raw_balance == 0 {
        return 0;
    }

    let record = match get_stake_record(env, &staker) {
        Some(r) => r,
        None => return raw_balance,
    };

    // SEC-013 §4: cap the staked amount at the current balance so a stale or
    // inconsistent record can never grant more voting power than the holder
    // actually has.
    let effective_staked = record.amount.min(raw_balance);
    let lock_duration_days = record.lock_duration / SECONDS_PER_DAY;
    let multiplier = voting_power_multiplier(lock_duration_days);
    let staked_power = effective_staked * multiplier / MULTIPLIER_PRECISION;
    let unstaked_power = raw_balance - effective_staked;
    staked_power + unstaked_power
}

/// SEC-013 §2: Returns the portion of `balance` that is free to move for
/// `owner` right now, i.e. `balance` minus any amount still locked under an
/// active [`StakeRecord`]. Used by `transfer` and `transfer_from` to enforce
/// the lock invariant — tokens committed to a stake cannot be transferred
/// (directly or via an allowance) until the lock expires.
pub fn transferable_balance(env: &Env, owner: &Address, balance: i128) -> i128 {
    match get_stake_record(env, owner) {
        Some(record) if env.ledger().timestamp() < record.locked_until => {
            let locked = record.amount.min(balance);
            balance - locked
        }
        _ => balance,
    }
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// The multiplier at 0 days must be exactly 1× (MIN_MULTIPLIER).
    #[test]
    fn test_multiplier_at_zero_days() {
        assert_eq!(voting_power_multiplier(0), MIN_MULTIPLIER);
    }

    /// The multiplier at MAX_LOCK_DAYS must be exactly 4× (MAX_MULTIPLIER).
    #[test]
    fn test_multiplier_at_max_days() {
        assert_eq!(voting_power_multiplier(MAX_LOCK_DAYS), MAX_MULTIPLIER);
    }

    /// Locks exceeding MAX_LOCK_DAYS are clamped to 4×.
    #[test]
    fn test_multiplier_clamped_above_max() {
        assert_eq!(voting_power_multiplier(MAX_LOCK_DAYS + 1), MAX_MULTIPLIER);
        assert_eq!(voting_power_multiplier(u64::MAX), MAX_MULTIPLIER);
    }

    /// At 182 days (roughly half of 365) the multiplier should be close to
    /// 2.5× (25_000).  Allow ±1 rounding unit due to integer division.
    #[test]
    fn test_multiplier_midpoint() {
        let mid = voting_power_multiplier(182);
        // 182/365 * 30_000 + 10_000 ≈ 24_986
        assert!(
            (mid - 24_986_i128).abs() <= 2,
            "midpoint multiplier out of expected range: {mid}"
        );
    }

    /// Multiplier must be monotonically non-decreasing over [0, MAX_LOCK_DAYS].
    #[test]
    fn test_multiplier_monotonic() {
        let mut prev = voting_power_multiplier(0);
        for days in 1..=MAX_LOCK_DAYS {
            let cur = voting_power_multiplier(days);
            assert!(
                cur >= prev,
                "multiplier decreased at day {days}: {prev} -> {cur}"
            );
            prev = cur;
        }
    }

    /// End-to-end: lock, observe the boosted voting power, verify the boost
    /// decays as the lock duration shrinks, then unlock once the lock expires.
    #[test]
    fn test_lock_boost_decay_and_unlock() {
        use soroban_sdk::testutils::Ledger;

        let env = Env::default();
        env.mock_all_auths();
        let staker = Address::generate(&env);

        // Seed a raw balance for the staker.
        crate::storage::set_balance(&env, &staker, 1_000);

        // No stake yet: voting power equals the raw balance (1×).
        assert_eq!(staked_voting_power(&env, staker.clone()), 1_000);

        // Lock for the full year -> 4× boost.
        let full_year = MAX_LOCK_DAYS * SECONDS_PER_DAY;
        stake(&env, staker.clone(), 1_000, full_year).unwrap();
        assert_eq!(staked_voting_power(&env, staker.clone()), 4_000);

        // Locked tokens are not transferable while the lock is active.
        assert_eq!(transferable_balance(&env, &staker, 1_000), 0);

        // A second concurrent position is rejected.
        assert_eq!(
            stake(&env, staker.clone(), 1, 0),
            Err(ContractError::AlreadyStaked)
        );

        // Unstaking before the lock expires is rejected.
        assert_eq!(
            unstake(&env, staker.clone()),
            Err(ContractError::StakeLocked)
        );

        // Advance to the unlock timestamp and release the position.
        env.ledger().set_timestamp(full_year);
        unstake(&env, staker.clone()).unwrap();

        // Boost is gone: voting power is back to the raw balance.
        assert_eq!(staked_voting_power(&env, staker.clone()), 1_000);
        assert_eq!(transferable_balance(&env, &staker, 1_000), 1_000);

        // Unstaking again fails: no active position.
        assert_eq!(
            unstake(&env, staker.clone()),
            Err(ContractError::StakeNotFound)
        );

        // A shorter lock yields a proportionally smaller boost (decay).
        let half_year = (MAX_LOCK_DAYS / 2) * SECONDS_PER_DAY;
        stake(&env, staker.clone(), 1_000, half_year).unwrap();
        let half_power = staked_voting_power(&env, staker.clone());
        assert!(
            half_power > 1_000 && half_power < 4_000,
            "expected a partial boost, got {half_power}"
        );
    }

    /// Invalid inputs are rejected at the entry points.
    #[test]
    fn test_stake_validation() {
        let env = Env::default();
        env.mock_all_auths();
        let staker = Address::generate(&env);
        crate::storage::set_balance(&env, &staker, 100);

        assert_eq!(
            stake(&env, staker.clone(), 0, 0),
            Err(ContractError::InvalidAmount)
        );
        assert_eq!(
            stake(&env, staker.clone(), 10, MAX_LOCK_DAYS * SECONDS_PER_DAY + 1),
            Err(ContractError::InvalidLockDuration)
        );
        assert_eq!(
            stake(&env, staker.clone(), 1_000, 0),
            Err(ContractError::InsufficientBalance)
        );
    }
}
