import { useState } from "react";
import type { DesktopPreferences } from "../../dto/desktopPreferences";
import type { ClientState } from "../../types";

const hourOptions = Array.from({ length: 24 }, (_, hour) => (
  <option key={hour} value={hour}>
    {String(hour).padStart(2, "0")}:00
  </option>
));

interface Props {
  preferences: DesktopPreferences;
  autostart: boolean;
  state: ClientState;
  onSave: (value: DesktopPreferences) => Promise<boolean>;
  onAutostart: (enabled: boolean) => Promise<boolean>;
  onTest: () => Promise<boolean>;
}

export function NotificationSettings({
  preferences: saved,
  autostart,
  state,
  onSave,
  onAutostart,
  onTest,
}: Props): JSX.Element {
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState("");

  async function save(changes: Partial<DesktopPreferences>): Promise<void> {
    setBusy(true);
    try {
      await onSave({ ...saved, ...changes });
    } finally {
      setBusy(false);
    }
  }

  function saveQuietHoursEnabled(enabled: boolean): Promise<void> {
    return save({
      quiet_start_hour: enabled ? 22 : null,
      quiet_end_hour: enabled ? 8 : null,
    });
  }

  function saveChannelMute(channelKey: string, muted: boolean): Promise<void> {
    return save({
      muted_channels: muted
        ? [...saved.muted_channels, channelKey]
        : saved.muted_channels.filter((key) => key !== channelKey),
    });
  }

  const snoozed = (saved.snoozed_until ?? 0) > Date.now() / 1000;
  const quietStartHour = saved.quiet_start_hour;
  const quietHoursEnabled = quietStartHour !== null;
  return (
    <section className="settingsSection">
      <h3>This device</h3>
      <fieldset disabled={busy}>
        <label className="checkRow">
          <input
            type="checkbox"
            checked={autostart}
            onChange={(event) => void onAutostart(event.currentTarget.checked)}
          />
          Start Nod when I sign in
        </label>
        <label className="checkRow">
          <input
            type="checkbox"
            checked={saved.hide_notification_content}
            onChange={(event) =>
              void save({
                hide_notification_content: event.currentTarget.checked,
              })
            }
          />
          Hide request content in notifications
        </label>
        <label className="checkRow">
          <input
            type="checkbox"
            checked={saved.load_remote_images}
            onChange={(event) =>
              void save({ load_remote_images: event.currentTarget.checked })
            }
          />
          Load remote request images
        </label>
        <small>
          Remote images contact the sender’s image host. Inline Markdown images
          remain hidden.
        </small>
        <button
          type="button"
          onClick={() =>
            void save({
              snoozed_until: snoozed
                ? null
                : Math.floor(Date.now() / 1000) + 3600,
            })
          }
        >
          {snoozed ? "Resume notifications" : "Snooze for one hour"}
        </button>
        {snoozed ? (
          <small>
            Paused until{" "}
            {new Date(saved.snoozed_until! * 1000).toLocaleTimeString()}
          </small>
        ) : null}
        <label className="checkRow">
          <input
            type="checkbox"
            checked={quietHoursEnabled}
            onChange={(event) =>
              void saveQuietHoursEnabled(event.currentTarget.checked)
            }
          />
          Quiet hours (this device’s local time)
        </label>
        {quietHoursEnabled ? (
          <div className="quietHours">
            <label>
              From
              <select
                value={quietStartHour}
                onChange={(event) =>
                  void save({
                    quiet_start_hour: Number(event.currentTarget.value),
                  })
                }
              >
                {hourOptions}
              </select>
            </label>
            <label>
              Until
              <select
                value={saved.quiet_end_hour!}
                onChange={(event) =>
                  void save({
                    quiet_end_hour: Number(event.currentTarget.value),
                  })
                }
              >
                {hourOptions}
              </select>
            </label>
          </div>
        ) : null}
        <h4>Mute notifications by channel</h4>
        <small>Muted requests still appear in your inbox.</small>
        {state.channels.map((channel) => {
          const channelKey = `${state.selected_server_id}:${channel.id}`;
          return (
            <label className="checkRow" key={channelKey}>
              <input
                type="checkbox"
                checked={saved.muted_channels.includes(channelKey)}
                onChange={(event) =>
                  void saveChannelMute(channelKey, event.currentTarget.checked)
                }
              />
              {channel.emoji} {channel.name}
            </label>
          );
        })}
        <button
          type="button"
          onClick={async () => {
            setBusy(true);
            try {
              setResult(
                (await onTest())
                  ? "Test sent to your system. If it does not appear, check Nod in system notification settings and Focus/Do Not Disturb."
                  : "Test failed. Check the error below.",
              );
            } finally {
              setBusy(false);
            }
          }}
        >
          Send test notification
        </button>
        <p role="status">{result}</p>
      </fieldset>
    </section>
  );
}
