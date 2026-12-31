// Why something did not work, in words for stderr. Shared by the bridges.

#[derive(Debug, PartialEq)]
pub struct Failure(pub String);

impl From<windows::core::Error> for Failure {
    fn from(error: windows::core::Error) -> Self {
        // A call that hands back nothing comes through as an error without a code.
        if error.code().is_ok() {
            return Self("Windows returned nothing".into());
        }
        let message = error.message().replace(['\r', '\n'], " ");
        Self(format!("{} (0x{:08X})", message.trim(), error.code().0))
    }
}

impl From<String> for Failure {
    fn from(why: String) -> Self {
        Self(why)
    }
}
