import { useEffect, useRef, useState } from "react";
import { queryHistory } from "../commands";
import type { NodRequest } from "../types";

interface Props {
  serverId: string;
  channelId?: string;
  onSelect: (request: NodRequest) => Promise<void>;
}

function appendOlderRequests(shown: NodRequest[], older: NodRequest[]): NodRequest[] {
  const shownIds = new Set(shown.map((request) => request.id));
  return shown.concat(older.filter((request) => !shownIds.has(request.id)));
}

export function HistorySearch({
  serverId,
  channelId,
  onSelect,
}: Props): JSX.Element {
  const [searchDraft, setSearchDraft] = useState("");
  const committedSearch = useRef("");
  const [result, setResult] = useState<NodRequest[]>([]);
  const [cursor, setCursor] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [loaded, setLoaded] = useState(false);
  const latestLoad = useRef(0);
  // Switching server or channel unmounts this list. Ignore its outstanding reply.
  useEffect(
    () => () => {
      latestLoad.current += 1;
    },
    [],
  );

  async function loadPage(before?: string): Promise<void> {
    if (busy) return;
    const loadId = ++latestLoad.current;
    const isCurrent = () => loadId === latestLoad.current;
    setBusy(true);
    setError("");
    if (!before) committedSearch.current = searchDraft;
    try {
      const page = await queryHistory({
        server_id: serverId,
        channel_id: channelId,
        search: committedSearch.current || undefined,
        before,
        limit: 25,
      });
      if (!isCurrent()) return;
      if (before) setResult((shown) => appendOlderRequests(shown, page.requests));
      else setResult(page.requests);
      setCursor(page.next_cursor ?? null);
      setLoaded(true);
    } catch (reason) {
      if (isCurrent()) setError(String(reason));
    } finally {
      if (isCurrent()) setBusy(false);
    }
  }
  return (
    <details className="historySearch">
      <summary>Search server history</summary>
      <p className="muted">
        Includes handled requests hidden from your inbox, within server
        retention.
      </p>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          void loadPage();
        }}
      >
        <label>
          History search
          <input
            type="search"
            value={searchDraft}
            onChange={(event) => setSearchDraft(event.currentTarget.value)}
            placeholder="Search or leave blank for recent history"
          />
        </label>
        <button type="submit" disabled={busy}>
          Search history
        </button>
      </form>
      {error ? <p role="alert">{error}</p> : null}
      {busy ? <p role="status">Loading history…</p> : null}
      {loaded && !result.length && !busy ? <p>No matching history.</p> : null}
      {result.map((request) => (
        <button
          className="requestCard"
          type="button"
          key={request.id}
          onClick={() => void onSelect(request)}
        >
          <span className={`status ${request.status}`} />
          <strong>{request.title}</strong>
          <span>
            {request.status} · {request.channel_id}
          </span>
          <time>{new Date(request.created_at).toLocaleString()}</time>
        </button>
      ))}
      {cursor ? (
        <button type="button" disabled={busy} onClick={() => void loadPage(cursor)}>
          Load older requests
        </button>
      ) : null}
    </details>
  );
}
