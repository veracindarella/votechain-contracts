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

use soroban_sdk::{symbol_short, Address, Env};

pub fn minted(env: &Env, to: &Address, amount: i128) {
    env.events()
        .publish((symbol_short!("mint"), to.clone()), amount);
}

pub fn transferred(env: &Env, from: &Address, to: &Address, amount: i128) {
    env.events().publish(
        (symbol_short!("transfer"), from.clone(), to.clone()),
        amount,
    );
}

pub fn burned(env: &Env, from: &Address, amount: i128) {
    env.events()
        .publish((symbol_short!("burn"), from.clone()), amount);
}

/// Emits an `admxfer` event when admin rights are transferred.
///
/// Topics: `("admxfer",)`  
/// Data: `(old_admin: Address, new_admin: Address)`
pub fn admin_transferred(env: &Env, old_admin: &Address, new_admin: &Address) {
    env.events().publish(
        (symbol_short!("admxfer"),),
        (old_admin.clone(), new_admin.clone()),
    );
}

/// Emits an `admpropose` event when a two-step admin rotation is proposed.
///
/// Topics: `("admpropose",)`  
/// Data: `(current_admin: Address, nominee: Address, expiry: u64)`
pub fn admin_transfer_proposed(env: &Env, admin: &Address, nominee: &Address, expiry: u64) {
    env.events()
        .publish((symbol_short!("admpropose"),), (admin.clone(), nominee.clone(), expiry));
}

/// Emits a `stklock` event when a staker locks tokens for boosted voting power.
///
/// Topics: `("stklock", staker)`  
/// Data: `(amount: i128, unlock_time: u64, boost_bps: u32)`
pub fn stake_locked(env: &Env, staker: &Address, amount: i128, unlock_time: u64, boost_bps: u32) {
    env.events().publish(
        (symbol_short!("stklock"), staker.clone()),
        (amount, unlock_time, boost_bps),
    );
}

/// Emits a `stkunstk` event when a staker withdraws locked tokens.
///
/// Topics: `("stkunstk", staker)`  
/// Data: `(amount: i128, unlock_time: u64)`
pub fn stake_unstaked(env: &Env, staker: &Address, amount: i128, unlock_time: u64) {
    env.events().publish(
        (symbol_short!("stkunstk"), staker.clone()),
        (amount, unlock_time),
    );
}

/// Emits a `stkboost` event when a staker's boosted balance is recomputed.
///
/// Topics: `("stkboost", staker)`  
/// Data: `(locked_amount: i128, boosted_amount: i128, boost_bps: u32, unlock_time: u64)`
pub fn stake_boost_updated(
    env: &Env,
    staker: &Address,
    locked_amount: i128,
    boosted_amount: i128,
    boost_bps: u32,
    unlock_time: u64,
) {
    env.events().publish(
        (symbol_short!("stkboost"), staker.clone()),
        (locked_amount, boosted_amount, boost_bps, unlock_time),
    );
}
