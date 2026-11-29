use super::{
    WifiAccessPoint, WifiCapabilities, WifiClientConfiguration, WifiConnectionErrorKind,
    WifiConnectionInfo, WifiConnectionState, WifiRadioState, WifiScanConfiguration,
    WifiScanResultCount, WifiScanResultRequest, WifiScanState,
};
use file_system::define_command;

define_command!(
    GET_WIFI_CAPABILITIES,
    Read,
    crate::kind::WIFI,
    0,
    (),
    WifiCapabilities
);
define_command!(
    GET_WIFI_RADIO_STATE,
    Read,
    crate::kind::WIFI,
    1,
    (),
    WifiRadioState
);
define_command!(
    SET_WIFI_RADIO_STATE,
    Write,
    crate::kind::WIFI,
    2,
    WifiRadioState,
    ()
);
define_command!(
    START_WIFI_SCAN,
    Write,
    crate::kind::WIFI,
    3,
    WifiScanConfiguration,
    ()
);
define_command!(
    GET_WIFI_SCAN_STATE,
    Read,
    crate::kind::WIFI,
    4,
    (),
    WifiScanState
);
define_command!(
    GET_WIFI_SCAN_RESULT_COUNT,
    Read,
    crate::kind::WIFI,
    5,
    (),
    WifiScanResultCount
);
// A generation mismatch returns InvalidArgument; fetch the count and restart enumeration.
define_command!(
    GET_WIFI_SCAN_RESULT,
    Read,
    crate::kind::WIFI,
    6,
    WifiScanResultRequest,
    WifiAccessPoint
);
define_command!(
    CONNECT_WIFI_CLIENT,
    Write,
    crate::kind::WIFI,
    7,
    WifiClientConfiguration,
    ()
);
define_command!(DISCONNECT_WIFI_CLIENT, Write, crate::kind::WIFI, 8, (), ());
define_command!(
    GET_WIFI_CONNECTION_STATE,
    Read,
    crate::kind::WIFI,
    9,
    (),
    WifiConnectionState
);
// Returns NotFound unless associated.
define_command!(
    GET_WIFI_CONNECTION_INFO,
    Read,
    crate::kind::WIFI,
    10,
    (),
    WifiConnectionInfo
);
define_command!(
    GET_WIFI_LAST_CONNECTION_ERROR,
    Read,
    crate::kind::WIFI,
    11,
    (),
    WifiConnectionErrorKind
);
