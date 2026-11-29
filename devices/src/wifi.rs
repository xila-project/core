//! Platform-independent Wi-Fi control plane; packet traffic remains in smoltcp.
//! Long operations are scheduled by controls and performed by a driver runner.
//! Profiles, persistence and reconnect policy belong to user space.
mod command;
mod types;
pub use command::{
    CONNECT_WIFI_CLIENT, DISCONNECT_WIFI_CLIENT, GET_WIFI_CAPABILITIES, GET_WIFI_CONNECTION_INFO,
    GET_WIFI_CONNECTION_STATE, GET_WIFI_LAST_CONNECTION_ERROR, GET_WIFI_RADIO_STATE,
    GET_WIFI_SCAN_RESULT, GET_WIFI_SCAN_RESULT_COUNT, GET_WIFI_SCAN_STATE, SET_WIFI_RADIO_STATE,
    START_WIFI_SCAN,
};
pub use types::{
    WifiAccessPoint, WifiAuthentication, WifiCapabilities, WifiClientConfiguration,
    WifiConnectionErrorKind, WifiConnectionInfo, WifiConnectionState, WifiPassword, WifiRadioState,
    WifiScanConfiguration, WifiScanPhase, WifiScanResultCount, WifiScanResultRequest,
    WifiScanState, WifiSsid,
};
