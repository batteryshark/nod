import { Trash2 } from "lucide-react";
import { useState } from "react";

interface Props {
  canClearChannel: boolean;
  serverName: string;
  channelName: string;
  onClearSelectedChannel: () => Promise<boolean>;
  onForgetSelectedServer: () => Promise<boolean>;
}

export function DestructiveSettingsControls({
  canClearChannel,
  serverName,
  channelName,
  onClearSelectedChannel,
  onForgetSelectedServer,
}: Props): JSX.Element {
  const [pendingAction, setPendingAction] = useState<"forget" | "clear" | null>(null);
  const [busy, setBusy] = useState(false);
  const actions = {
    forget: {
      question: `Forget ${serverName} on this device? You will need a new enrollment code to reconnect. Other devices keep their access.`,
      run: onForgetSelectedServer,
    },
    clear: {
      question: `Hide handled requests in ${channelName} for your account? Pending requests remain available. You can find handled requests again using server history.`,
      run: onClearSelectedChannel,
    },
  };
  const confirmation = pendingAction && actions[pendingAction];

  async function confirmAction(run: () => Promise<boolean>): Promise<void> {
    setBusy(true);
    try {
      const succeeded = await run();
      if (succeeded) setPendingAction(null);
    } finally {
      setBusy(false);
    }
  }

  return (
    <footer>
      <button
        type="button"
        className="danger"
        disabled={busy}
        onClick={() => setPendingAction("forget")}
      >
        <Trash2 size={16} />
        Forget server
      </button>
      <button
        type="button"
        disabled={busy || !canClearChannel}
        onClick={() => setPendingAction("clear")}
      >
        <Trash2 size={16} />
        Clear handled requests
      </button>
      {confirmation ? (
        <div role="group" aria-label="Confirm action">
          <p>{confirmation.question}</p>
          <button
            type="button"
            className="danger"
            disabled={busy}
            onClick={() => confirmAction(confirmation.run)}
          >
            {busy ? "Working…" : "Confirm"}
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={() => setPendingAction(null)}
          >
            Cancel
          </button>
        </div>
      ) : null}
    </footer>
  );
}
