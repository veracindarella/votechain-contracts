# Leaderboard Badges & Tiers

This document defines the badge and tier system used on the voter leaderboard and voter profile pages.

## Overview

Voters earn **tiers** based on their overall standing and **badges** based on specific achievements. Tiers are displayed next to a voter's name on the leaderboard and profile; badges are shown in a grid on the voter profile page and as small icons on the leaderboard.

All thresholds are evaluated against the current leaderboard snapshot (see "Evaluation" below).

## Tiers

Tiers are mutually exclusive — a voter holds exactly one tier at a time, determined by their rank on the leaderboard.

| Tier | Name | Criteria | Display |
|------|------|----------|---------|
| 1 | **Diamond** | Rank in the top 1% of active voters (minimum 10 voters required) | 💎 Diamond badge, gold text |
| 2 | **Gold** | Rank in the top 5% (excluding Diamond) | 🥇 Gold badge, amber text |
| 3 | **Silver** | Rank in the top 15% (excluding Diamond and Gold) | 🥈 Silver badge, gray text |
| 4 | **Bronze** | Rank in the top 30% (excluding higher tiers) | 🥉 Bronze badge, bronze text |
| 5 | **Participant** | All other voters with at least 1 vote | No tier badge |

**Notes:**
- Percentile ranks are computed as `ceil(rank / totalActiveVoters * 100)`.
- "Active voters" are voters with at least one vote in the current leaderboard window.
- If fewer than 10 active voters exist, Diamond is not awarded; the top voter receives Gold.
- Ties are broken by total votes, then by earliest first vote.

## Badges

Badges are independent of tiers and can be earned in any combination. Each badge is awarded once and persists on the voter's profile.

### Participation Badges

| Badge | Icon | Criteria | Threshold |
|-------|------|----------|-----------|
| **First Vote** | 🗳️ | Cast your first vote | ≥ 1 vote |
| **Getting Started** | 🌱 | Cast 10 votes | ≥ 10 votes |
| **Active Voter** | ⚡ | Cast 50 votes | ≥ 50 votes |
| **Power Voter** | 🔥 | Cast 200 votes | ≥ 200 votes |
| **Legend** | 🏆 | Cast 1,000 votes | ≥ 1,000 votes |

### Streak Badges

A **participation streak** is the number of consecutive days (UTC) on which a voter cast at least one vote. The streak resets when a day is missed.

| Badge | Icon | Criteria | Threshold |
|-------|------|----------|-----------|
| **On a Roll** | 📈 | 3-day participation streak | ≥ 3 days |
| **Week Warrior** | 📅 | 7-day participation streak | ≥ 7 days |
| **Consistent** | 🗓️ | 30-day participation streak | ≥ 30 days |
| **Unstoppable** | 🚀 | 100-day participation streak | ≥ 100 days |

### Ranking Badges

| Badge | Icon | Criteria | Threshold |
|-------|------|----------|-----------|
| **Top 1%** | 💎 | Finish in the top 1% of the leaderboard | Rank ≤ 1% (min 10 voters) |
| **Top 10** | 🎯 | Finish in the top 10 of the leaderboard | Rank ≤ 10 |
| **Podium** | 🏅 | Finish in the top 3 of the leaderboard | Rank ≤ 3 |
| **Number One** | 👑 | Reach rank #1 on the leaderboard | Rank = 1 |

### Activity Badges

| Badge | Icon | Criteria | Threshold |
|-------|------|----------|-----------|
| **Most Active** | 📊 | Highest vote count in the current leaderboard window | Rank #1 by votes |
| **Rising Star** | 🌟 | Gain 25+ votes within a 7-day window | ≥ 25 votes in 7 days |
| **Early Bird** | 🐦 | Vote within the first 24 hours of a new leaderboard period | Vote in first 24h |
| **Night Owl** | 🦉 | Cast a vote between 00:00 and 05:00 UTC | ≥ 1 vote in window |

### Community Badges

| Badge | Icon | Criteria | Threshold |
|-------|------|----------|-----------|
| **Profile Complete** | ✅ | Complete all profile fields | 100% profile completion |
| **Verified Voter** | 🔒 | Verified account | Verification complete |

## Display Rules

### Leaderboard Page

- Each row shows the voter's **tier badge** (if any) immediately after their name.
- Up to **3 badge icons** are shown per row, ordered by rarity (Legend → Number One → Top 1% → … → First Vote). Remaining badges are indicated with a `+N` counter.
- Hovering or focusing a badge icon shows a tooltip with the badge name and criteria.
- Badges are rendered as accessible elements with `aria-label` set to the badge name.

### Voter Profile Page

- The profile header shows the voter's **tier**, **rank**, **total votes**, and **current participation streak**.
- A **Badges** section displays all earned badges in a grid, each with icon, name, and the date it was earned.
- Unearned badges are shown in a muted "locked" state with the criteria needed to earn them (optional, controlled by a feature flag).
- A **History** section lists the voter's recent votes (most recent first) with timestamp and item voted on, paginated (20 per page).

### Ordering & Rarity

Badges are ordered by the following rarity ranking (rarest first):

1. Legend
2. Number One
3. Top 1%
4. Podium
5. Unstoppable
6. Top 10
7. Consistent
8. Most Active
9. Power Voter
10. Week Warrior
11. Rising Star
12. Active Voter
13. On a Roll
14. Early Bird
15. Night Owl
16. Getting Started
17. First Vote
18. Profile Complete
19. Verified Voter

## Evaluation

- Badges and tiers are evaluated on a scheduled job (default: hourly) against the current leaderboard snapshot.
- Streak badges are evaluated daily at 00:05 UTC.
- Once earned, a badge is never revoked, even if the voter's rank or streak later changes.
- Tier is **not** persisted — it is computed on read from the current leaderboard snapshot.

## Data Model

```ts
type BadgeId =
  | 'first_vote' | 'getting_started' | 'active_voter' | 'power_voter' | 'legend'
  | 'on_a_roll' | 'week_warrior' | 'consistent' | 'unstoppable'
  | 'top_1_percent' | 'top_10' | 'podium' | 'number_one'
  | 'most_active' | 'rising_star' | 'early_bird' | 'night_owl'
  | 'profile_complete' | 'verified_voter';

interface EarnedBadge {
  id: BadgeId;
  earnedAt: string; // ISO 8601
}

type TierId = 'diamond' | 'gold' | 'silver' | 'bronze' | 'participant';
```

## Adding a New Badge

1. Add the badge to the `BadgeId` union and to the rarity ordering above.
2. Add its definition (name, icon, criteria, threshold) to the badge registry in the leaderboard module.
3. Implement the evaluation rule in the badge evaluator.
4. Update this document with the new badge's row in the appropriate table.
5. Add a test covering the threshold boundary (just below and at the threshold).