// Copyright 2024 VoteChain Contributors
// SPDX-License-Identifier: Apache-2.0

import { RedisClientType } from 'redis';
import { LEADERBOARD_CACHE_TTL_SECONDS } from '../middleware/redisCache';

type MaybeRedis = RedisClientType | null | undefined;

export type LeaderboardTier = 'bronze' | 'silver' | 'gold' | 'platinum';

export interface BadgeDefinition {
  id: string;
  name: string;
  description: string;
  /** Human-readable rule used to award the badge. */
  criteria: string;
}

export interface VoterBadge {
  id: string;
  name: string;
  description: string;
}

export interface VoteHistoryEntry {
  proposal_id: string;
  weight: number;
  timestamp: number;
}

export interface LeaderboardEntry {
  address: string;
  votes_cast: number;
  proposals_participated: number;
  total_weight_cast: number;
  rank: number;
  tier: LeaderboardTier;
  badges: VoterBadge[];
}

/**
 * Badge catalogue. Every badge awarded by the leaderboard service is defined
 * here so the rules are documented in one place and can be surfaced in the UI.
 */
export const BADGE_DEFINITIONS: readonly BadgeDefinition[] = [
  {
    id: 'top-1-percent',
    name: 'Top 1%',
    description: 'Ranked within the top 1% of voters on the leaderboard.',
    criteria: 'Leaderboard rank <= ceil(total voters * 0.01), minimum 1.',
  },
  {
    id: 'most-active',
    name: 'Most Active',
    description: 'One of the most active voters by number of votes cast.',
    criteria: 'At least MOST_ACTIVE_MIN_VOTES votes cast.',
  },
  {
    id: 'streak-7',
    name: 'Week Streak',
    description: 'Voted on at least 7 consecutive days.',
    criteria: 'Participation streak >= 7 days.',
  },
  {
    id: 'streak-30',
    name: 'Month Streak',
    description: 'Voted on at least 30 consecutive days.',
    criteria: 'Participation streak >= 30 days.',
  },
  {
    id: 'prolific',
    name: 'Prolific',
    description: 'Participated in a large number of proposals.',
    criteria: 'At least PROLIFIC_MIN_PROPOSALS distinct proposals.',
  },
] as const;

const BADGE_BY_ID: Record<string, BadgeDefinition> = Object.fromEntries(
  BADGE_DEFINITIONS.map((b) => [b.id, b]),
);

/** Minimum votes cast to earn the "Most Active" badge. */
export const MOST_ACTIVE_MIN_VOTES = 50;
/** Minimum distinct proposals to earn the "Prolific" badge. */
export const PROLIFIC_MIN_PROPOSALS = 25;
/** Streak thresholds (in consecutive days) for streak badges. */
export const STREAK_BADGE_THRESHOLDS = [7, 30] as const;

/** Tier thresholds based on votes cast. */
export const TIER_THRESHOLDS: readonly { tier: LeaderboardTier; minVotes: number }[] = [
  { tier: 'platinum', minVotes: 100 },
  { tier: 'gold', minVotes: 50 },
  { tier: 'silver', minVotes: 10 },
  { tier: 'bronze', minVotes: 0 },
];

/**
 * Computes the tier for a voter based on their vote count.
 */
export function computeTier(votesCast: number): LeaderboardTier {
  for (const { tier, minVotes } of TIER_THRESHOLDS) {
    if (votesCast >= minVotes) return tier;
  }
  return 'bronze';
}

/**
 * Computes the badges earned by a voter.
 *
 * @param stats Voter statistics.
 * @param rank Optional leaderboard rank (1-based) used for the top-1% badge.
 * @param totalVoters Optional total number of ranked voters.
 */
export function computeBadges(
  stats: {
    votes_cast: number;
    proposals_participated: number;
    participation_streak: number;
  },
  rank?: number,
  totalVoters?: number,
): VoterBadge[] {
  const earned: VoterBadge[] = [];

  if (
    rank !== undefined &&
    totalVoters !== undefined &&
    totalVoters > 0 &&
    rank <= Math.max(1, Math.ceil(totalVoters * 0.01))
  ) {
    earned.push(toBadge('top-1-percent'));
  }

  if (stats.votes_cast >= MOST_ACTIVE_MIN_VOTES) {
    earned.push(toBadge('most-active'));
  }

  if (stats.participation_streak >= STREAK_BADGE_THRESHOLDS[0]) {
    earned.push(toBadge('streak-7'));
  }
  if (stats.participation_streak >= STREAK_BADGE_THRESHOLDS[1]) {
    earned.push(toBadge('streak-30'));
  }

  if (stats.proposals_participated >= PROLIFIC_MIN_PROPOSALS) {
    earned.push(toBadge('prolific'));
  }

  return earned;
}

function toBadge(id: string): VoterBadge {
  const def = BADGE_BY_ID[id];
  return { id: def.id, name: def.name, description: def.description };
}

/**
 * Computes the current participation streak (in consecutive days) from a
 * voter's vote history. A streak counts backwards from the most recent vote
 * day, allowing the streak to remain "active" if the last vote was today or
 * yesterday.
 */
export function computeParticipationStreak(
  history: VoteHistoryEntry[],
  now: number = Date.now(),
): number {
  if (history.length === 0) return 0;

  const dayMs = 24 * 60 * 60 * 1000;
  const dayOf = (ts: number) => Math.floor(ts / dayMs);

  const uniqueDays = Array.from(new Set(history.map((h) => dayOf(h.timestamp)))).sort(
    (a, b) => b - a,
  );

  const today = dayOf(now);
  // If the most recent vote is older than yesterday, the streak is broken.
  if (today - uniqueDays[0] > 1) return 0;

  let streak = 1;
  for (let i = 1; i < uniqueDays.length; i++) {
    if (uniqueDays[i - 1] - uniqueDays[i] === 1) {
      streak++;
    } else {
      break;
    }
  }
  return streak;
}

const LEADERBOARD_CACHE_KEY_PREFIX = 'leaderboard:data:';
const VOTER_HISTORY_KEY_SUFFIX = ':history';
const MAX_HISTORY_ENTRIES = 500;

/**
 * Computes the top 50 voters by proposal participation count.
 * Results are cached for the configured TTL. Returns an empty list when Redis
 * is unavailable.
 */
export async function getLeaderboard(
  redisClient: MaybeRedis,
  filterKey = "",
): Promise<LeaderboardEntry[]> {
  if (!redisClient?.isOpen) return [];

  const cacheKey = `${LEADERBOARD_CACHE_KEY_PREFIX}${filterKey}`;

  const cached = await redisClient.get(cacheKey);
  if (cached) {
    return JSON.parse(cached) as LeaderboardEntry[];
  }

  // In production, this would query the indexer or database.
  const rawLeaderboard: Omit<LeaderboardEntry, 'tier' | 'badges'>[] = [];
  const totalVoters = rawLeaderboard.length;

  const leaderboard: LeaderboardEntry[] = rawLeaderboard.map((entry) => {
    const streak = await getParticipationStreak(redisClient, entry.address);
    return {
      ...entry,
      tier: computeTier(entry.votes_cast),
      badges: computeBadges(
        {
          votes_cast: entry.votes_cast,
          proposals_participated: entry.proposals_participated,
          participation_streak: streak,
        },
        entry.rank,
        totalVoters,
      ),
    };
  });

  await redisClient.setEx(
    cacheKey,
    LEADERBOARD_CACHE_TTL_SECONDS,
    JSON.stringify(leaderboard)
  );

  return leaderboard;
}

/**
 * Invalidates the leaderboard cache when vote data changes.
 */
export async function invalidateLeaderboardCache(
  redisClient: MaybeRedis
): Promise<void> {
  if (!redisClient?.isOpen) return;
  for await (const key of redisClient.scanIterator({
    MATCH: `${LEADERBOARD_CACHE_KEY_PREFIX}*`,
  })) {
    await redisClient.del(key);
  }
}

/**
 * Warms the leaderboard cache proactively after an indexer update (#525).
 *
 * Called immediately after cache invalidation so the first user to read the
 * leaderboard after an update always gets a cache hit rather than paying the
 * compute cost of a cold load.
 *
 * Uses the default (empty string) filterKey to warm the base leaderboard.
 * Additional filter variants can be passed via the filterKeys parameter.
 */
export async function warmLeaderboardCache(
  redisClient: MaybeRedis,
  filterKeys: string[] = [""],
): Promise<void> {
  if (!redisClient?.isOpen) return;
  for (const key of filterKeys) {
    await getLeaderboard(redisClient, key);
  }
}

/**
 * Updates a voter's participation stats.
 * Called by the indexer when processing on-chain votes.
 *
 * After recording the vote:
 * 1. Invalidates stale cache entries.
 * 2. Warms the cache so the next read is a hit (#525).
 */
export async function recordVote(
  redisClient: MaybeRedis,
  address: string,
  weight: number,
  proposalId: string
): Promise<void> {
  if (!redisClient?.isOpen) return;

  const key = `voter:${address}`;
  await redisClient.hIncrBy(key, 'votes_cast', 1);
  await redisClient.hIncrByFloat(key, 'total_weight_cast', weight);
  await redisClient.sAdd(`voter:${address}:proposals`, proposalId);

  // Append to the voter's history list (most recent first, capped).
  const historyKey = `${key}${VOTER_HISTORY_KEY_SUFFIX}`;
  const historyEntry: VoteHistoryEntry = {
    proposal_id: proposalId,
    weight,
    timestamp: Date.now(),
  };
  await redisClient.lPush(historyKey, JSON.stringify(historyEntry));
  await redisClient.lTrim(historyKey, 0, MAX_HISTORY_ENTRIES - 1);

  await invalidateLeaderboardCache(redisClient);
  // Warm cache immediately after invalidation (#525)
  await warmLeaderboardCache(redisClient);
}

/**
 * Retrieves the vote history for a specific address, most recent first.
 */
export async function getVoteHistory(
  redisClient: MaybeRedis,
  address: string,
): Promise<VoteHistoryEntry[]> {
  if (!redisClient?.isOpen) return [];

  const raw = await redisClient.lRange(
    `voter:${address}${VOTER_HISTORY_KEY_SUFFIX}`,
    0,
    MAX_HISTORY_ENTRIES - 1,
  );
  const history: VoteHistoryEntry[] = [];
  for (const item of raw) {
    try {
      history.push(JSON.parse(item) as VoteHistoryEntry);
    } catch {
      // Skip malformed entries.
    }
  }
  return history;
}

async function getParticipationStreak(
  redisClient: MaybeRedis,
  address: string,
): Promise<number> {
  const history = await getVoteHistory(redisClient, address);
  return computeParticipationStreak(history);
}

/**
 * Retrieves vote history, participation streak, tier and badges for a voter.
 */
export async function getVoterStats(
  redisClient: MaybeRedis,
  address: string
): Promise<{
  address: string;
  votes_cast: number;
  proposals_participated: number;
  total_weight_cast: number;
  participation_streak: number;
  tier: LeaderboardTier;
  badges: VoterBadge[];
  history: VoteHistoryEntry[];
}> {
  if (!redisClient?.isOpen) {
    return {
      address,
      votes_cast: 0,
      proposals_participated: 0,
      total_weight_cast: 0,
      participation_streak: 0,
      tier: computeTier(0),
      badges: [],
      history: [],
    };
  }

  const key = `voter:${address}`;
  const stats = await redisClient.hGetAll(key);
  const proposalCount = await redisClient.sCard(`voter:${address}:proposals`);
  const history = await getVoteHistory(redisClient, address);

  const votesCast = parseInt(stats['votes_cast'] ?? '0', 10);
  const participationStreak = computeParticipationStreak(history);

  return {
    address,
    votes_cast: votesCast,
    proposals_participated: proposalCount,
    total_weight_cast: parseFloat(stats['total_weight_cast'] ?? '0'),
    participation_streak: participationStreak,
    tier: computeTier(votesCast),
    badges: computeBadges({
      votes_cast: votesCast,
      proposals_participated: proposalCount,
      participation_streak: participationStreak,
    }),
    history,
  };
}
