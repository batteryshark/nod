use anyhow::Result;

use super::{RuntimeCommand, RuntimeCommandOutcome as Outcome, RuntimePort};

pub(crate) async fn execute_runtime_command(
    runtime: &mut impl RuntimePort,
    command: RuntimeCommand,
) -> Result<Outcome> {
    use RuntimeCommand::*;

    let state = |snapshot| Outcome::State(Box::new(snapshot));
    Ok(match command {
        Enroll(params) => {
            let mut snapshot = runtime.enroll(params).await?;
            // Enrollment returns a state snapshot; starting sync here matches
            // the startup path that already-registered devices use.
            if let Err(error) = runtime.connect_sync().await {
                snapshot.last_error = Some(format!(
                    "Enrollment completed. Sync could not start: {error}"
                ));
            }
            state(snapshot)
        }
        Refresh => state(runtime.refresh().await?),
        ConnectSync => {
            runtime.connect_sync().await?;
            Outcome::None
        }
        SelectServer(params) => state(runtime.select_server(params).await?),
        ForgetServer(params) => state(runtime.forget_server(params).await?),
        SelectChannel(params) => state(runtime.select_channel(params).await?),
        SelectAllChannels => state(runtime.select_all_channels().await?),
        QueryHistory(query) => {
            let page = runtime.query_history(query.clone()).await?;
            Outcome::History { query, page }
        }
        SelectRequest(params) => state(runtime.select_request(params).await?),
        SubmitOption(params) => Outcome::Request(Box::new(runtime.submit_option(params).await?)),
        ClearChannel(params) => state(runtime.clear_channel(params).await?),
        SetSubscription(params) => state(runtime.set_subscription(params).await?),
        SetNotificationPreference(params) => {
            state(runtime.set_notification_preference(params).await?)
        }
        ListDevices => Outcome::Devices(runtime.list_devices().await?),
        RenameDevice(params) => Outcome::Device(Box::new(runtime.rename_device(params).await?)),
        RevokeDevice(params) => state(runtime.revoke_device(params).await?),
    })
}
