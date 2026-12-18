use super::Fixture;
use crate::hashing;
use soroban_sdk::{xdr::ToXdr, Bytes, BytesN};

#[test]
fn nonce_uses_big_endian_bytes() {
    let f = Fixture::new();
    let e = &f.env;
    let nonce = 0x0102_0304_0506_0708_u64;
    let condition = f.condition_hash(1);
    let mut prefix = f.pact.address.clone().to_xdr(e);
    prefix.append(&f.buyer.clone().to_xdr(e));
    prefix.append(&f.seller.clone().to_xdr(e));
    let digest = |bytes: [u8; 8]| {
        let mut raw = prefix.clone();
        raw.extend_from_array(&bytes);
        raw.extend_from_array(&condition.to_array());
        e.crypto().sha256(&raw).to_bytes()
    };
    let actual = hashing::pact_id(e, &f.pact.address, &f.buyer, &f.seller, nonce, &condition);
    assert_eq!(actual, digest([1, 2, 3, 4, 5, 6, 7, 8]));
    assert_ne!(actual, digest(nonce.to_le_bytes()));
}

#[test]
fn each_receipt_integer_is_big_endian() {
    let e = &soroban_sdk::Env::default();
    let id = BytesN::from_array(e, &[0x42; 32]);
    let seller = 0x0102_0304_0506_0708_090a_0b0c_0d0e_0f10_i128;
    let buyer = 0x1112_1314_1516_1718_191a_1b1c_1d1e_1f20_i128;
    let ledger = 0x0102_0304_u32;
    let actual = hashing::receipt_leaf(e, &id, 2, seller, buyer, None, ledger);
    let digest = |a: [u8; 16], b: [u8; 16], l: [u8; 4]| {
        let mut raw = Bytes::from_slice(e, b"pactwright-receipt-v1");
        raw.extend_from_array(&id.to_array());
        raw.extend_from_array(&[0, 0, 0, 2]);
        raw.extend_from_array(&a);
        raw.extend_from_array(&b);
        raw.extend_from_array(&[0; 32]);
        raw.extend_from_array(&l);
        e.crypto().sha256(&raw).to_bytes()
    };
    let (a, b, l) = (
        seller.to_be_bytes(),
        buyer.to_be_bytes(),
        ledger.to_be_bytes(),
    );
    assert_eq!(actual, digest(a, b, l));
    assert_ne!(actual, digest(seller.to_le_bytes(), b, l));
    assert_ne!(actual, digest(a, buyer.to_le_bytes(), l));
    assert_ne!(actual, digest(a, b, ledger.to_le_bytes()));
}
