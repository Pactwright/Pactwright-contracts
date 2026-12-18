use super::Fixture;
use crate::{MeterTerms, Metering, OpenParams, Silence};
use soroban_sdk::{
    map, vec,
    xdr::{FromXdr, ToXdr},
    IntoVal, Map, Symbol, Val, Vec,
};

#[test]
fn open_params_match_the_facilitator_wire_layout() {
    let f = Fixture::new();
    let e = &f.env;
    let sym = |s: &str| Symbol::new(e, s);
    for price in [None, Some(0_i128), Some(1000)] {
        let mut p = f.params(42);
        let meter: Vec<Val> = match price {
            None => vec![e, sym("None").into_val(e)],
            Some(unit_price) => {
                let meter_key = f.condition_hash(7);
                p.meter = Metering::Units(MeterTerms {
                    unit_price,
                    meter_key: meter_key.clone(),
                });
                let terms: Map<Symbol, Val> = map![
                    e,
                    (sym("meter_key"), meter_key.into_val(e)),
                    (sym("unit_price"), unit_price.into_val(e))
                ];
                vec![e, sym("Units").into_val(e), terms.into_val(e)]
            }
        };
        let expected: Map<Symbol, Val> = map![
            e,
            (sym("buyer"), p.buyer.into_val(e)),
            (sym("cap"), p.cap.into_val(e)),
            (sym("condition_hash"), p.condition_hash.into_val(e)),
            (sym("meter"), meter.into_val(e)),
            (sym("nonce"), p.nonce.into_val(e)),
            (sym("seller"), p.seller.into_val(e)),
            (sym("settle_deadline"), p.settle_deadline.into_val(e)),
            (sym("silence"), 1_u32.into_val(e)),
            (sym("verdict_deadline"), p.verdict_deadline.into_val(e))
        ];
        let bytes = p.clone().to_xdr(e);
        assert_eq!(bytes, expected.to_xdr(e));
        assert_eq!(OpenParams::from_xdr(e, &bytes).unwrap(), p);
    }
}

#[test]
fn silence_has_two_distinct_numeric_tags() {
    let e = &soroban_sdk::Env::default();
    let refund = Silence::Refund.to_xdr(e);
    let pay = Silence::Pay.to_xdr(e);
    assert_eq!(refund, 1_u32.to_xdr(e));
    assert_eq!(pay, 2_u32.to_xdr(e));
    assert_ne!(refund, pay);
    assert_eq!(Silence::from_xdr(e, &pay).unwrap(), Silence::Pay);
    assert!(Silence::from_xdr(e, &3_u32.to_xdr(e)).is_err());
}
