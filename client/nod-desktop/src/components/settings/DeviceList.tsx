import { Check, ChevronDown, Trash2 } from "lucide-react";
import { useState } from "react";
import type { UserDevice } from "../../types";

interface DeviceListProps {
  devices: UserDevice[];
  onRenameDevice: (deviceId: string, name: string) => Promise<boolean>;
  onRevokeDevice: (deviceId: string) => Promise<boolean>;
}

export function DeviceList({
  devices,
  onRenameDevice,
  onRevokeDevice,
}: DeviceListProps): JSX.Element {
  const [renameDraft, setRenameDraft] = useState<{
    deviceId: string;
    name: string;
  } | null>(null);
  const [confirmRevokeId, setConfirmRevokeId] = useState<string | null>(null);
  const [revoking, setRevoking] = useState(false);

  async function saveRename(): Promise<void> {
    if (!renameDraft) return;
    if (await onRenameDevice(renameDraft.deviceId, renameDraft.name)) {
      setRenameDraft(null);
    }
  }

  async function revokeDevice(deviceId: string): Promise<void> {
    setRevoking(true);
    try {
      if (await onRevokeDevice(deviceId)) setConfirmRevokeId(null);
    } finally {
      setRevoking(false);
    }
  }

  return (
    <section className="settingsSection">
      <h3>Devices</h3>
      {devices.map((device) => (
        <div className="deviceRow" key={device.id}>
          {renameDraft?.deviceId === device.id ? (
            <input
              aria-label="Device name"
              value={renameDraft.name}
              onChange={(event) =>
                setRenameDraft({ ...renameDraft, name: event.currentTarget.value })
              }
            />
          ) : (
            <span>{device.name}</span>
          )}
          <small>
            {device.platform}
            {device.is_current ? " current" : ""}
          </small>
          {renameDraft?.deviceId === device.id ? (
            <button
              type="button"
              aria-label="Save device name"
              onClick={() => void saveRename()}
              disabled={renameDraft.name.trim().length === 0}
            >
              <Check size={14} />
            </button>
          ) : (
            <button
              type="button"
              aria-label={`Rename ${device.name}`}
              onClick={() =>
                setRenameDraft({ deviceId: device.id, name: device.name })
              }
            >
              <ChevronDown size={14} />
            </button>
          )}
          <button
            type="button"
            className="dangerIcon"
            aria-label={`Revoke ${device.name}`}
            onClick={() => setConfirmRevokeId(device.id)}
          >
            <Trash2 size={14} />
          </button>
          {confirmRevokeId === device.id ? (
            <div role="group" aria-label="Confirm revocation">
              <p>
                Revoke {device.name}?{" "}
                {device.is_current
                  ? "This device will disconnect immediately."
                  : "It will lose access immediately."}{" "}
                A new enrollment code is required to reconnect.
              </p>
              <button
                type="button"
                className="danger"
                disabled={revoking}
                onClick={() => void revokeDevice(device.id)}
              >
                Revoke device
              </button>
              <button
                type="button"
                disabled={revoking}
                onClick={() => setConfirmRevokeId(null)}
              >
                Cancel
              </button>
            </div>
          ) : null}
        </div>
      ))}
    </section>
  );
}
