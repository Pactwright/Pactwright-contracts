use super::{signing_key, Fixture, CAP, VERDICT_LEDGERS};
use crate::{hashing, ReleaseReason, Verdict};
use ed25519_dalek::Signer;
use soroban_sdk::{
    map, testutils::Events as _, vec, Address, Bytes, IntoVal, Map, Symbol, Val, Vec,
};

fn check_chain(settle: bool) {
    let f = Fixture::new();
    let e = &f.env;
    let key = Bytes::from_slice(e, b"pactwright-chain-01");
    let nonce = hashing::nonce_from_key(e, &key);
    let first = e.crypto().sha256(&key).to_array();
    assert_eq!(nonce.to_be_bytes(), first[..8]);
    let id = f.open(nonce);
    assert_eq!(
        id,
        hashing::pact_id(
            e,
            &f.pact.address,
            &f.buyer,
            &f.seller,
            nonce,
            &f.condition_hash(1)
        )
    );
    let sym = |s: &str| Symbol::new(e, s);
    let (transition, topic, seller, envelope, data) = if settle {
        let amount = CAP / 3;
        let att = f.attestation(&id, Verdict::Allow, amount);
        let signature = f.sign(&att);
        let mut changed = att.clone();
        changed.envelope_hash = f.condition_hash(2);
        assert!(f
            .pact
            .try_record_verdict(&id, &changed, &signature)
            .is_err());
        f.pact.record_verdict(&id, &att, &signature);
        let stored = f.pact.get_pact(&id);
        assert_eq!(stored.envelope_hash, Some(att.envelope_hash.clone()));

        // The delivery signature is off-chain and binds the response to this pact.
        let body = e
            .crypto()
            .sha256(&Bytes::from_slice(e, b"delivery"))
            .to_bytes();
        let digest = hashing::delivery_message(e, &id, &body);
        let signer = signing_key(5);
        let sig = signer.sign(&digest.to_array());
        let public = signer.verifying_key();
        public.verify_strict(&digest.to_array(), &sig).unwrap();
        let other = hashing::delivery_message(e, &f.condition_hash(3), &body);
        assert!(public.verify_strict(&other.to_array(), &sig).is_err());

        f.pact.settle(&id, &amount);
        (
            2,
            "settled",
            amount,
            stored.envelope_hash,
            map![
                e,
                (sym("pact_id"), id.into_val(e)),
                (sym("to_buyer"), (CAP - amount).into_val(e)),
                (sym("to_seller"), amount.into_val(e))
            ],
        )
    } else {
        f.advance_to(f.now() + VERDICT_LEDGERS + 1);
        f.pact.release(&id);
        (
            3,
            "released",
            0,
            None,
            map![
                e,
                (sym("pact_id"), id.into_val(e)),
                (sym("reason"), ReleaseReason::Silence.into_val(e)),
                (sym("to_buyer"), CAP.into_val(e))
            ],
        )
    };
    let data: Map<Symbol, Val> = data;
    let topics: Vec<Val> = vec![e, sym("pact").into_val(e), sym(topic).into_val(e)];
    let expected: Vec<(Address, Vec<Val>, Val)> =
        vec![e, (f.pact.address.clone(), topics, data.into_val(e))];
    assert_eq!(
        e.events().all().filter_by_contract(&f.pact.address),
        expected
    );

    // The terminal event omits the verdict envelope. A silence release has none.
    let leaf = hashing::receipt_leaf(e, &id, transition, seller, CAP - seller, envelope, f.now());
    let mut raw = Bytes::from_slice(e, b"pactwright-receipt-v1");
    raw.extend_from_array(&id.to_array());
    raw.extend_from_array(&transition.to_be_bytes());
    raw.extend_from_array(&seller.to_be_bytes());
    raw.extend_from_array(&(CAP - seller).to_be_bytes());
    raw.extend_from_array(&if settle { [0xee; 32] } else { [0; 32] });
    raw.extend_from_array(&f.now().to_be_bytes());
    let reference = e.crypto().sha256(&raw).to_bytes();
    assert_eq!(leaf, reference);

    // A sorted two-leaf proof, checked against the independently encoded receipt.
    let sibling = [0x55; 32];
    let mut nodes = [sibling, leaf.to_array()];
    nodes.sort();
    let root = e
        .crypto()
        .sha256(&Bytes::from_slice(e, &nodes.concat()))
        .to_array();
    let mut proof = Bytes::from_array(e, &reference.to_array());
    if reference.to_array() < sibling {
        proof.extend_from_array(&sibling);
    } else {
        let mut left = Bytes::from_array(e, &sibling);
        left.append(&proof);
        proof = left;
    }
    assert_eq!(root, e.crypto().sha256(&proof).to_array());
    nodes[0][0] ^= 1;
    assert_ne!(
        root,
        e.crypto()
            .sha256(&Bytes::from_slice(e, &nodes.concat()))
            .to_array()
    );
}

#[test]
fn signed_settlement_to_merkle_root() {
    check_chain(true);
}

#[test]
fn silent_release_to_merkle_root() {
    check_chain(false);
}
