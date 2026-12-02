import { HistorySearch } from "./HistorySearch";
import { ChevronDown, ChevronRight } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { requestPreview, orderedRequests } from "../domain";
import type { NodRequest, RequestStatus } from "../types";

interface RequestListProps {
  requests: NodRequest[];
  serverId: string;
  channelId?: string;
  onSelect: (request: NodRequest) => Promise<void>;
  selectedRequestId: string | null;
}

// Mirrors the macOS inbox: Pending opens expanded, Handled stays tucked away
// until there is nothing left to act on. The parent keys this component by
// channel, so switching channels resets the expansion state.
export function RequestList({
  requests,
  serverId,
  channelId,
  onSelect,
  selectedRequestId,
}: RequestListProps): JSX.Element {
  const [search, setSearch] = useState("");
  const [status, setStatus] = useState<RequestStatus | "all">("all");
  const [since, setSince] = useState("");
  const term = search.trim().toLocaleLowerCase();
  const ordered = useMemo(
    () => orderedInboxRows(requests, term, status, since),
    [requests, term, status, since],
  );
  // orderedRequests puts every pending row before the handled rows.
  const firstHandled = ordered.findIndex(
    (request) => request.status !== "pending",
  );
  const pendingCount = firstHandled === -1 ? ordered.length : firstHandled;
  const handledCount = ordered.length - pendingCount;
  const [pendingExpanded, setPendingExpanded] = useState(true);
  const [handledExpanded, setHandledExpanded] = useState(false);

  const hasPending = pendingCount > 0;
  useEffect(() => {
    if (!hasPending) {
      setHandledExpanded(true);
    }
  }, [hasPending]);

  function selectAdjacentRequest(direction: "ArrowDown" | "ArrowUp"): void {
    const selected = ordered.findIndex((row) => row.id === selectedRequestId);
    const adjacent = direction === "ArrowDown" ? selected + 1 : selected - 1;
    const index = Math.max(0, Math.min(adjacent, ordered.length - 1));
    const request = ordered[index];
    if (request) void onSelect(request);
  }

  function card(request: NodRequest): JSX.Element {
    return (
      <button
        type="button"
        key={request.id}
        aria-pressed={request.id === selectedRequestId}
        className={
          request.id === selectedRequestId
            ? "requestCard active"
            : "requestCard"
        }
        onClick={() => void onSelect(request)}
      >
        <span className={`status ${request.status}`} />
        <strong>{request.title}</strong>
        <span>
          {request.channel_id} · {requestPreview(request)}
        </span>
        <time>{new Date(request.created_at).toLocaleString()}</time>
      </button>
    );
  }

  return (
    <section
      className="requestList"
      aria-label="Requests"
      onKeyDown={(event) => {
        if (
          (event.key !== "ArrowDown" && event.key !== "ArrowUp") ||
          !(event.target instanceof HTMLButtonElement) ||
          !event.target.classList.contains("requestCard")
        )
          return;
        event.preventDefault();
        selectAdjacentRequest(event.key);
      }}
    >
      <div className="inboxFilters">
        <label>
          Search
          <input
            type="search"
            value={search}
            placeholder="Title, content or request ID"
            onChange={(event) => setSearch(event.currentTarget.value)}
          />
        </label>
        <label>
          Status
          <select
            value={status}
            onChange={(event) =>
              setStatus(event.currentTarget.value as RequestStatus | "all")
            }
          >
            <option value="all">All</option>
            <option value="pending">Pending</option>
            <option value="resolved">Resolved</option>
            <option value="expired">Expired</option>
            <option value="cancelled">Cancelled</option>
          </select>
        </label>
        <label>
          Since
          <input
            type="date"
            value={since}
            onChange={(event) => setSince(event.currentTarget.value)}
          />
        </label>
      </div>
      {ordered.length === 0 ? <p className="empty">No Requests</p> : null}
      {hasPending ? (
        <>
          <SectionHeader
            title="Pending"
            count={pendingCount}
            expanded={pendingExpanded}
            onToggle={() => setPendingExpanded((expanded) => !expanded)}
          />
          {pendingExpanded ? ordered.slice(0, pendingCount).map(card) : null}
        </>
      ) : null}
      {handledCount > 0 ? (
        <>
          <SectionHeader
            title="Handled"
            count={handledCount}
            expanded={handledExpanded}
            onToggle={() => setHandledExpanded((expanded) => !expanded)}
          />
          {handledExpanded || term || status !== "all" || since
            ? ordered.slice(pendingCount).map(card)
            : null}
        </>
      ) : null}
      <HistorySearch
        serverId={serverId}
        channelId={channelId}
        onSelect={onSelect}
      />
    </section>
  );
}

function orderedInboxRows(
  requests: NodRequest[],
  term: string,
  status: RequestStatus | "all",
  since: string,
): NodRequest[] {
  if (!term && status === "all" && !since) return orderedRequests(requests);

  function matches(request: NodRequest): boolean {
    if (status !== "all" && request.status !== status) return false;
    if (since && request.created_at.slice(0, 10) < since) return false;
    if (!term) return true;
    return [
      request.title,
      request.summary,
      request.body_markdown,
      request.id,
      ...request.fields.map((field) => field.value),
    ].some((text) => text.toLocaleLowerCase().includes(term));
  }

  // An invalid timestamp compares as tied with every time in its rank.
  // Even a discarded row can then change the order of the matches.
  const hasInvalidDate = requests.some((request) =>
    Number.isNaN(Date.parse(request.created_at)),
  );
  if (hasInvalidDate) {
    return orderedRequests(requests).filter(matches);
  }
  return orderedRequests(requests.filter(matches));
}

interface SectionHeaderProps {
  title: string;
  count: number;
  expanded: boolean;
  onToggle: () => void;
}

function SectionHeader({
  title,
  count,
  expanded,
  onToggle,
}: SectionHeaderProps): JSX.Element {
  return (
    <button
      type="button"
      className="sectionHeader"
      aria-expanded={expanded}
      onClick={onToggle}
    >
      {expanded ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
      {title}
      <span className="sectionCount">{count}</span>
    </button>
  );
}
