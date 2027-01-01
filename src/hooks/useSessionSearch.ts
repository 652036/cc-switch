import { useCallback, useMemo, useRef } from "react";
import type { SessionMeta } from "@/types";

interface UseSessionSearchOptions {
  sessions: SessionMeta[];
  providerFilter: string;
}

interface UseSessionSearchResult {
  search: (query: string) => SessionMeta[];
}

function buildSearchableMetadata(session: SessionMeta): string {
  return [
    session.sessionId,
    session.title,
    session.summary,
    session.projectDir,
    session.sourcePath,
  ]
    .filter(Boolean)
    .join(" ")
    .toLowerCase();
}

/**
 * 惰性元数据搜索（仅在非空查询时按需构建小写检索缓存）
 * 索引会话元数据（ID、标题、摘要、项目目录、源路径）
 */
export function useSessionSearch({
  sessions,
  providerFilter,
}: UseSessionSearchOptions): UseSessionSearchResult {
  const sortedFilteredByProvider = useMemo(() => {
    const filtered =
      providerFilter === "all"
        ? [...sessions]
        : sessions.filter((s) => s.providerId === providerFilter);
    filtered.sort((a, b) => {
      const aTs = a.lastActiveAt ?? a.createdAt ?? 0;
      const bTs = b.lastActiveAt ?? b.createdAt ?? 0;
      return bTs - aTs;
    });
    return filtered;
  }, [sessions, providerFilter]);

  const metadataCacheRef = useRef<{
    sessions: SessionMeta[];
    entries: Map<SessionMeta, string>;
  } | null>(null);

  const search = useCallback(
    (query: string): SessionMeta[] => {
      const needle = query.trim();
      if (!needle) {
        return sortedFilteredByProvider;
      }

      let cache = metadataCacheRef.current;
      if (!cache || cache.sessions !== sessions) {
        const entries = new Map<SessionMeta, string>();
        for (const session of sessions) {
          entries.set(session, buildSearchableMetadata(session));
        }
        cache = { sessions, entries };
        metadataCacheRef.current = cache;
      }

      const tokens = needle.toLowerCase().split(/\s+/).filter(Boolean);
      if (tokens.length === 0) {
        return sortedFilteredByProvider;
      }

      const { entries } = cache;
      return sortedFilteredByProvider.filter((session) => {
        const haystack = entries.get(session) ?? "";
        for (let i = 0; i < tokens.length; i++) {
          if (!haystack.includes(tokens[i])) {
            return false;
          }
        }
        return true;
      });
    },
    [sessions, sortedFilteredByProvider],
  );

  return { search };
}
