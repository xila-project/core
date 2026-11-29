#![no_main]

use authentication::fuzzing::{parse_group_record, parse_user_record};
use libfuzzer_sys::fuzz_target;

// The account readers: user records in `/system/accounts/users` and group
// records in `/system/accounts/groups`, parsed with miniserde. A corrupted or
// edited storage image makes these files untrusted.
fuzz_target!(|data: &[u8]| {
    if let Ok(user) = parse_user_record(data, "fuzz") {
        assert_eq!(user.get_name(), "fuzz", "the file name is authoritative");
        let _ = (user.get_home(), user.get_hash(), user.get_salt());
    }
    if let Ok(group) = parse_group_record(data) {
        let _ = group.get_name();
    }
});
