//! The SC1 fixtures, one module per check family, the SC2 passive
//! fixtures (`passive`), the SC3 out-of-band fixtures (`sc3`), the SC4
//! structural checks, the SC5 checks, the SC6 race and rate checks, the
//! SR2 safe host/URL surface checks and the SR3 injection signal family.

pub mod access;
pub mod adversarial;
pub mod dialect;
pub mod files;
pub mod oob;
pub mod passive;
pub mod redirect;
pub mod reflection;
pub mod sc3;
pub mod sc3_adv;
pub mod sc5;
pub mod sc6;
pub mod sc7;
pub mod sr2;
pub mod sr3;
pub mod sr3_crlf;
pub mod sr3_deser;
pub mod sr3_ssti;
pub mod sr3_ssti_error;
pub mod sr3_xpath;
pub mod sr4_gql;
pub mod sr4_negative;
pub mod sr4_ssrf;
pub mod sr4_wcd;
pub mod sr4_xxe;
pub mod structural;
pub mod timing;
