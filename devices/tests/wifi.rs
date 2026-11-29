use device::wifi::{
    CONNECT_WIFI_CLIENT, DISCONNECT_WIFI_CLIENT, GET_WIFI_CAPABILITIES, GET_WIFI_CONNECTION_INFO,
    GET_WIFI_CONNECTION_STATE, GET_WIFI_LAST_CONNECTION_ERROR, GET_WIFI_RADIO_STATE,
    GET_WIFI_SCAN_RESULT, GET_WIFI_SCAN_RESULT_COUNT, GET_WIFI_SCAN_STATE, SET_WIFI_RADIO_STATE,
    START_WIFI_SCAN, WifiAccessPoint, WifiAuthentication, WifiCapabilities,
    WifiClientConfiguration, WifiConnectionErrorKind, WifiConnectionState, WifiPassword,
    WifiRadioState, WifiScanConfiguration, WifiScanPhase, WifiScanResultCount,
    WifiScanResultRequest, WifiScanState, WifiSsid,
};
use file_system::ControlCommand;

#[test]
fn bounded_names_and_credentials_are_validated() {
    assert!(WifiSsid::new(&[]).is_err());
    assert!(WifiSsid::new(&[b'a'; 33]).is_err());
    assert_eq!(
        WifiSsid::new(&[0xff; 32]).unwrap().as_bytes().unwrap(),
        &[0xff; 32]
    );
    let mut config =
        WifiClientConfiguration::new(b"xila", WifiAuthentication::WPA2_PERSONAL, b"password")
            .unwrap();
    assert!(config.validate().is_ok());
    config.credential.length = 65;
    assert!(config.validate().is_err());
    assert!(WifiClientConfiguration::new(b"xila", WifiAuthentication::OPEN, b"secret").is_err());
    assert!(
        WifiClientConfiguration::new(b"xila", WifiAuthentication::WPA2_PERSONAL, b"short").is_err()
    );
    assert!(
        WifiClientConfiguration::new(b"xila", WifiAuthentication::WPA2_PERSONAL, &[b'f'; 64])
            .is_ok()
    );
    assert!(
        WifiClientConfiguration::new(b"xila", WifiAuthentication::WPA2_PERSONAL, &[b'z'; 64])
            .is_err()
    );
    assert!(WifiClientConfiguration::new(b"xila", WifiAuthentication::WPA3_PERSONAL, b"a").is_ok());
    assert!(!format!("{:?}", config).contains("password"));
}

#[test]
fn control_payloads_have_fixed_layouts() {
    assert_eq!(size_of::<WifiSsid>(), 33);
    assert_eq!(size_of::<WifiPassword>(), 65);
    assert_eq!(size_of::<WifiAccessPoint>(), 42);
    assert_eq!(size_of::<WifiClientConfiguration>(), 107);
    assert_eq!(size_of::<WifiScanState>(), 8);
    assert_eq!(size_of::<WifiScanResultRequest>(), 8);
    assert_eq!(size_of::<WifiScanResultCount>(), 8);
    assert_eq!(size_of::<WifiCapabilities>(), 4);
    assert_eq!(size_of::<WifiScanConfiguration>(), 4);
    assert_eq!(size_of::<WifiRadioState>(), 1);
    assert_eq!(size_of::<WifiConnectionState>(), 1);
    assert_eq!(size_of::<WifiConnectionErrorKind>(), 1);
    assert_eq!(size_of::<WifiScanPhase>(), 1);
}

#[test]
fn command_numbers_and_kind_are_stable() {
    let identifiers = [
        GET_WIFI_CAPABILITIES::IDENTIFIER,
        GET_WIFI_RADIO_STATE::IDENTIFIER,
        SET_WIFI_RADIO_STATE::IDENTIFIER,
        START_WIFI_SCAN::IDENTIFIER,
        GET_WIFI_SCAN_STATE::IDENTIFIER,
        GET_WIFI_SCAN_RESULT_COUNT::IDENTIFIER,
        GET_WIFI_SCAN_RESULT::IDENTIFIER,
        CONNECT_WIFI_CLIENT::IDENTIFIER,
        DISCONNECT_WIFI_CLIENT::IDENTIFIER,
        GET_WIFI_CONNECTION_STATE::IDENTIFIER,
        GET_WIFI_CONNECTION_INFO::IDENTIFIER,
        GET_WIFI_LAST_CONNECTION_ERROR::IDENTIFIER,
    ];
    for (number, identifier) in identifiers.iter().enumerate() {
        assert_eq!(identifier.get_kind(), b'w');
        assert_eq!(identifier.get_number() as usize, number);
    }
}

#[test]
fn clearing_credentials_erases_owned_bytes_and_length() {
    let mut credential = WifiPassword::new(b"private-key").unwrap();
    assert!(!format!("{credential:?}").contains("private-key"));
    credential.clear();
    assert_eq!(credential.length, 0);
    assert_eq!(credential.bytes, [0; 64]);
}
