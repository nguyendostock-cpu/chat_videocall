//! `flutter_rust_bridge` v2 domain-split Control Plane facade (`WP-10`, `api-design.md` §4.2).

pub mod auth;
pub mod calls;
pub mod contacts;
pub mod conversations;
pub mod dto;
pub mod dto_auth;
pub mod dto_calls;
pub mod dto_chat;
pub mod dto_events;
pub mod dto_phase4;
pub mod dto_storage;
pub mod error;
pub mod media;
pub mod messages;
pub mod phase4_backup;
pub mod phase4_e2ee;
pub mod phase4_storage;
pub mod phase4_telemetry;
pub mod storage_management;
pub mod system;

/// flutter_rust_bridge:ignore
mod call_event_handlers;
/// flutter_rust_bridge:ignore
mod call_events;
/// flutter_rust_bridge:ignore
mod call_recovery;
/// flutter_rust_bridge:ignore
mod call_state;
/// flutter_rust_bridge:ignore
mod conversation_sync;
/// flutter_rust_bridge:ignore
mod event_bridge;
/// flutter_rust_bridge:ignore
mod event_queries;
/// flutter_rust_bridge:ignore
mod mappers;
/// flutter_rust_bridge:ignore
mod mappers_chat;
/// flutter_rust_bridge:ignore
mod phase4_disk_probe;
/// flutter_rust_bridge:ignore
mod phase4_e2ee_bridge;
/// flutter_rust_bridge:ignore
mod phase4_e2ee_bridge_helpers;
/// flutter_rust_bridge:ignore
mod phase4_e2ee_ops;
/// flutter_rust_bridge:ignore
mod phase4_e2ee_pipeline;
/// flutter_rust_bridge:ignore
mod phase4_e2ee_sender_keys;
/// flutter_rust_bridge:ignore
mod phase4_e2ee_state;
/// flutter_rust_bridge:ignore
mod phase4_headroom;
/// flutter_rust_bridge:ignore
mod phase4_state;
/// flutter_rust_bridge:ignore
mod phase4_transport_bridge;
/// flutter_rust_bridge:ignore
mod runtime;
/// flutter_rust_bridge:ignore
mod runtime_bootstrap;
/// flutter_rust_bridge:ignore
mod runtime_wipe;
/// flutter_rust_bridge:ignore
mod sfu_bridge;
/// flutter_rust_bridge:ignore
mod sfu_event_handlers;
/// flutter_rust_bridge:ignore
mod sfu_media_sync;
/// flutter_rust_bridge:ignore
mod sfu_state;
/// flutter_rust_bridge:ignore
mod sfu_upgrade_state;
/// flutter_rust_bridge:ignore
mod sfu_viewport_state;
/// flutter_rust_bridge:ignore
mod sfu_wire_parser;
/// flutter_rust_bridge:ignore
mod ws_connector;
/// flutter_rust_bridge:ignore
mod ws_supervisor;

pub use dto::{
    AppLifecyclePhase, ClientPlatform, ConnectionStateDto, CoreInitConfig, MaintenanceReportDto,
    MediaTransferStateDto, NetworkStatus, TimelineMarkerKindDto,
};
pub use dto_auth::{
    AbuseReportInput, AuthConfigDto, AuthSessionDto, BlockedUserDto, CreateInviteInput, DeviceDto,
    InviteDto, InviteTypeDto, LoginInput, RegisterInput, UserProfileDto,
};
pub use dto_calls::{
    CallMediaKindDto, CallMediaStateDto, CallSignalEventDto, IceCandidateDto, IceServerDto,
    IceServersConfigDto, SfuJoinInfoDto,
};
pub use dto_chat::{
    ConversationDetailDto, ConversationEventDto, ConversationMemberDto, ConversationSummaryDto,
    CreateConversationInput, FtsSearchHitDto, MediaMetadataDto, MemberRoleDto, MessageDto,
    MessageTypeDto, PageDirectionDto,
};
pub use dto_events::{CoreEventEnvelope, CoreEventKind};
pub use dto_phase4::{
    BackupExportReportDto, BackupImportReportDto, ConversationE2eeStatusDto,
    DbEncryptionMigrationReportDto, DbEncryptionStatusDto, E2eeDeviceKeysStatusDto,
    E2eeKeyChangeNoticeDto, LanTransferProgressDto, LanTransferSessionDto, MediaRegionOptionDto,
    MediaRegionStatusDto, NseSpoolIngestReportDto, SafetyNumberDto, SframeKeyMaterialDto,
    StoragePressureReportDto, TelemetryStatusDto, TransportDiagnosticsDto,
};
pub use dto_storage::{
    ConversationStorageUsageDto, StorageAlertLevelDto, StorageBreakdownDto, StorageCleanupPlanDto,
    StorageCleanupResultDto, StoragePolicyDto,
};
pub use error::{CoreError, CoreErrorCode};

#[cfg(test)]
/// flutter_rust_bridge:ignore
mod call_events_tests;
#[cfg(test)]
/// flutter_rust_bridge:ignore
mod call_recovery_tests;
#[cfg(test)]
/// flutter_rust_bridge:ignore
mod phase2_tests;
#[cfg(test)]
/// flutter_rust_bridge:ignore
mod phase3_sfu_tests;
#[cfg(test)]
/// flutter_rust_bridge:ignore
mod phase4_tests;
#[cfg(test)]
/// flutter_rust_bridge:ignore
mod resilience_tests;
#[cfg(test)]
/// flutter_rust_bridge:ignore
mod storage_management_tests;
#[cfg(test)]
/// flutter_rust_bridge:ignore
mod tests;
