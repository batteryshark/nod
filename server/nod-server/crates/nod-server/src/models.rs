mod channel;
mod delivery;
mod device;
mod issuer;
mod request;
mod sync;
mod user;

pub use channel::{Channel, CreateChannelRequest};
pub use delivery::{NotificationDelivery, NotificationDeliveryMode};
pub use device::{
    AdminDevice, CurrentUserResponse, Device, DevicePlatform, DeviceSigningKeyRequest,
    EnrollDeviceRequest, EnrollDeviceResponse, UpdateDevicePreferencesRequest,
    UpdatePushTokenRequest, UpdateUserDeviceRequest, UserDevice,
};
pub use issuer::{
    AdminIssuerToken, CreateIssuerTokenRequest, IssuerToken, MoveIssuerTokenRequest,
    NewIssuerTokenResponse,
};
pub use request::{
    CardField, CardLink, CreateDecisionRequest, CreatedDecisionRequest, Decision, DecisionRequest,
    DecisionResolution, DecisionSignatureRecord, OptionKind, RequestNotification, RequestOption,
    RequestStatus, SubmitDecisionRequest, SubmitDecisionSignature, UserDecision,
};
pub use sync::SyncEnvelope;
pub use user::{
    AdminUser, AdminUserSubscriptionUpdate, CreateEnrollmentCodeRequest, CreateUserRequest,
    EnrollmentCodeResponse, EnrollmentQr, UpdateSubscriptionRequest, UpdateUserRequest,
    UpdateUserSubscriptionsRequest, User,
};

fn default_signature_algorithm() -> String {
    crate::signing::DEFAULT_ALGORITHM.to_string()
}
