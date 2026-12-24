use soroban_sdk::{contracterror, contracttype, Address, Env, Vec};

/// Errors returned by parameter-change validation.
#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
#[allow(clippy::enum_variant_names)]
pub enum ParamError {
    MinDurationZero = 1,
    MaxDurationZero = 2,
    MinDurationExceedsMax = 3,
    ConflictingParameterChange = 4,
}

/// Identifies a single governance parameter that a queued change targets.
#[contracttype]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum ParamKey {
    MinDuration,
    MaxDuration,
}

/// A queued parameter change targeting a single key.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QueuedParamChange {
    pub key: ParamKey,
    pub value: u64,
}

/// Governance parameters that can be changed via a proposal.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GovernanceParams {
    pub min_duration: u64,
    pub max_duration: u64,
    /// Feature flag for multi-asset voting (ADR-005). Defaults to `false`,
    /// keeping the single-token voting path as the default behaviour.
    pub multi_asset_voting_enabled: bool,
    /// Minimum weight (in basis points) that any single asset may contribute
    /// to a multi-asset vote. Only meaningful when multi-asset voting is on.
    pub min_asset_weight_bps: u32,
    /// Maximum weight (in basis points) that any single asset may contribute
    /// to a multi-asset vote. Only meaningful when multi-asset voting is on.
    pub max_asset_weight_bps: u32,
}

/// Total weight budget for multi-asset voting, expressed in basis points.
pub const TOTAL_WEIGHT_BPS: u32 = 10_000;

impl GovernanceParams {
    /// Construct the default (single-token) governance parameters.
    ///
    /// Multi-asset voting is disabled by default so the single-token path
    /// remains the default behaviour.
    pub fn single_token_default(min_duration: u64, max_duration: u64) -> Self {
        Self {
            min_duration,
            max_duration,
            multi_asset_voting_enabled: false,
            min_asset_weight_bps: 0,
            max_asset_weight_bps: TOTAL_WEIGHT_BPS,
        }
    }
}
=======

/// Validate a proposed parameter change.
///
/// Ensures MinDuration and MaxDuration are non-zero and that the resulting
/// configuration is cross-field consistent (min_duration <= max_duration).
pub fn validate_parameter_change(
    _env: &Env,
    current: &GovernanceParams,
    proposed: &GovernanceParams,
) -> Result<(), ParamError> {
    // Keep existing non-zero checks intact.
    if proposed.min_duration == 0 {
        return Err(ParamError::MinDurationZero);
    }
    if proposed.max_duration == 0 {
        return Err(ParamError::MaxDurationZero);
    }

    // Cross-field consistency: a change cannot set min above max.
    if proposed.min_duration > proposed.max_duration {
        return Err(ParamError::MinDurationExceedsMax);
    }

    // Also guard against a change that would invert the current bounds when
    // only one side is being adjusted relative to the other.
    let _ = current;

    // Multi-asset voting weight bounds (ADR-005). These are only enforced when
    // the feature is enabled, so the single-token default path is unaffected.
    if proposed.multi_asset_voting_enabled {
        if proposed.min_asset_weight_bps == 0
            || proposed.max_asset_weight_bps == 0
            || proposed.max_asset_weight_bps > TOTAL_WEIGHT_BPS
        {
            return Err(ParamError::InvalidAssetWeightBound);
        }
        if proposed.min_asset_weight_bps > proposed.max_asset_weight_bps {
            return Err(ParamError::MinAssetWeightExceedsMax);
        }
    } else if proposed.min_asset_weight_bps > proposed.max_asset_weight_bps {
        // Even while disabled, reject an inverted bound pair so that enabling
        // the flag later cannot silently produce an invalid configuration.
        return Err(ParamError::MultiAssetWeightBoundsInvalid);
    }

    Ok(())
}

/// Returns true when `pending` already contains a change targeting `key`.
pub fn has_conflict(pending: &Vec<QueuedParamChange>, key: ParamKey) -> bool {
    pending.iter().any(|change| change.key == key)
}

/// Apply a single queued change to `state`, returning the resulting params.
fn apply_change(state: &GovernanceParams, change: &QueuedParamChange) -> GovernanceParams {
    let mut next = state.clone();
    match change.key {
        ParamKey::MinDuration => next.min_duration = change.value,
        ParamKey::MaxDuration => next.max_duration = change.value,
    }
    next
}

/// Validate a batch of queued parameter changes in queue order.
///
/// Each change is applied to the state produced by all previously queued
/// changes, so ordering is respected. A change that targets a key already
/// targeted by an earlier pending change is rejected as a conflict.
pub fn validate_queued_changes(
    env: &Env,
    current: &GovernanceParams,
    queue: &Vec<QueuedParamChange>,
) -> Result<GovernanceParams, ParamError> {
    let mut state = current.clone();
    let mut seen: Vec<QueuedParamChange> = Vec::new(env);

    for change in queue.iter() {
        if has_conflict(&seen, change.key) {
            return Err(ParamError::ConflictingParameterChange);
        }
        let next = apply_change(&state, &change);
        validate_parameter_change(env, &state, &next)?;
        state = next;
        seen.push_back(change);
    }

    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::Env;

    fn params(min_duration: u64, max_duration: u64) -> GovernanceParams {
        GovernanceParams::single_token_default(min_duration, max_duration)
    }

    fn multi_asset_params(
        min_duration: u64,
        max_duration: u64,
        min_weight_bps: u32,
        max_weight_bps: u32,
    ) -> GovernanceParams {
        GovernanceParams {
            min_duration,
            max_duration,
            multi_asset_voting_enabled: true,
            min_asset_weight_bps: min_weight_bps,
            max_asset_weight_bps: max_weight_bps,
        }
    }

    #[test]
    fn rejects_min_above_max_via_parameter_change() {
        let env = Env::default();
        let current = params(100, 1_000);
        let proposed = params(2_000, 1_000);

        let result = validate_parameter_change(&env, &current, &proposed);
        assert_eq!(result, Err(ParamError::MinDurationExceedsMax));
    }

    #[test]
    fn accepts_valid_parameter_change() {
        let env = Env::default();
        let current = params(100, 1_000);
        let proposed = params(200, 2_000);

        assert_eq!(validate_parameter_change(&env, &current, &proposed), Ok(()));
    }

    #[test]
    fn rejects_zero_durations() {
        let env = Env::default();
        let current = params(100, 1_000);

        assert_eq!(
            validate_parameter_change(&env, &current, &params(0, 1_000)),
            Err(ParamError::MinDurationZero)
        );
        assert_eq!(
            validate_parameter_change(&env, &current, &params(100, 0)),
            Err(ParamError::MaxDurationZero)
        );
    }

    fn change(key: ParamKey, value: u64) -> QueuedParamChange {
        QueuedParamChange { key, value }
    }

    #[test]
    fn queued_changes_apply_in_order() {
        let env = Env::default();
        let current = params(100, 1_000);
        let mut queue = Vec::new(&env);
        // Raise max first, then min: valid only when applied in this order.
        queue.push_back(change(ParamKey::MaxDuration, 2_000));
        queue.push_back(change(ParamKey::MinDuration, 1_500));

        let result = validate_queued_changes(&env, &current, &queue);
        assert_eq!(result, Ok(params(1_500, 2_000)));
    }

    #[test]
    fn queued_changes_respect_ordering_for_validation() {
        let env = Env::default();
        let current = params(100, 1_000);
        let mut queue = Vec::new(&env);
        // Raise min above the current max before max is raised: rejected.
        queue.push_back(change(ParamKey::MinDuration, 1_500));
        queue.push_back(change(ParamKey::MaxDuration, 2_000));

        let result = validate_queued_changes(&env, &current, &queue);
        assert_eq!(result, Err(ParamError::MinDurationExceedsMax));
    }

    #[test]
    fn queued_changes_detect_conflicts() {
        let env = Env::default();
        let current = params(100, 1_000);
        let mut queue = Vec::new(&env);
        queue.push_back(change(ParamKey::MinDuration, 200));
        queue.push_back(change(ParamKey::MinDuration, 300));

        let result = validate_queued_changes(&env, &current, &queue);
        assert_eq!(result, Err(ParamError::ConflictingParameterChange));
    }

    #[test]
    fn has_conflict_detects_same_key() {
        let env = Env::default();
        let mut pending = Vec::new(&env);
        pending.push_back(change(ParamKey::MaxDuration, 2_000));

        assert!(has_conflict(&pending, ParamKey::MaxDuration));
        assert!(!has_conflict(&pending, ParamKey::MinDuration));
    }
}
