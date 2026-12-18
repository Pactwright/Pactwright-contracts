//! `pact` (M2 escrow) and the vendored Accensa `RefundVault` (M0 refunds) sharing one token SAC
//! (ROADMAP C-47, issue #139).
//!
//! Sellers can serve both modes on the same USDC SAC. These tests deploy the untouched
//! `vendor/wasm/refund_vault.wasm` next to `pact` and pin the M0 flows (full refund, partial
//! refund, double-refund rejection, one stroop short, unauthorized caller) and the isolation
//! between the two contracts' token balances: a `RefundVault` refund only ever draws the seller's
//! vault float, and a `pact` settle/release only ever draws that pact's escrow.

use soroban_sdk::{
    testutils::{MockAuth, MockAuthInvoke},
    token::StellarAssetClient,
    IntoVal,
};

use super::*;
use crate::{hashing, PactState, Verdict};

mod refund_vault {
    soroban_sdk::contractimport!(file = "../../vendor/wasm/refund_vault.wasm");
}

const REFUND_WINDOW_LEDGERS: u32 = 17_280;

struct VaultFixture {
    f: Fixture,
    vault: refund_vault::Client<'static>,
    vault_id: Address,
}

impl VaultFixture {
    fn new() -> Self {
        let f = Fixture::new();
        let vault_id = f.env.register(refund_vault::WASM, ());
        let vault = refund_vault::Client::new(&f.env, &vault_id);
        vault.initialize(&f.seller, &f.token.address, &REFUND_WINDOW_LEDGERS);
        VaultFixture { f, vault, vault_id }
    }

    /// The seller tops up the vault float held for M0 refunds.
    fn fund_vault(&self, amount: i128) {
        StellarAssetClient::new(&self.f.env, &self.f.token.address).mint(&self.f.seller, &amount);
        self.vault.deposit(&self.f.seller, &amount);
    }

    /// Off-chain M0 pact id: bound to the payment token SAC (ADR-027).
    fn m0_pact_id(&self, nonce: u64) -> BytesN<32> {
        let params = self.f.params(nonce);
        hashing::pact_id(
            &self.f.env,
            &self.f.token.address,
            &params.buyer,
            &params.seller,
            params.nonce,
            &params.condition_hash,
        )
    }

    /// The buyer's direct M0 payment to the seller through the shared SAC.
    fn m0_pay(&self, amount: i128) {
        self.f
            .token
            .transfer(&self.f.buyer, &self.f.seller, &amount);
    }

    fn vault_balance(&self) -> i128 {
        self.f.balance(&self.vault_id)
    }
}

#[test]
fn m0_full_refund_returns_the_whole_cap_from_vault_to_buyer() {
    let vf = VaultFixture::new();
    let f = &vf.f;
    let float = 3 * CAP;
    vf.fund_vault(float);

    let pact_id = vf.m0_pact_id(1);
    vf.m0_pay(CAP);
    assert_eq!(f.balance(&f.buyer), FUNDS - CAP);
    assert_eq!(f.balance(&f.seller), CAP);
    assert_eq!(vf.vault_balance(), float);
    assert_eq!(f.escrow_balance(), 0);

    vf.vault.refund(&pact_id, &f.buyer, &CAP, &f.now());

    assert_eq!(f.balance(&f.buyer), FUNDS);
    assert_eq!(f.balance(&f.seller), CAP);
    assert_eq!(vf.vault_balance(), float - CAP);
    assert_eq!(f.escrow_balance(), 0);
    assert_eq!(
        f.balance(&f.buyer) + f.balance(&f.seller) + vf.vault_balance() + f.escrow_balance(),
        FUNDS + float,
        "tokens must be conserved across buyer, seller, vault and pact"
    );
}

#[test]
fn m0_partial_refund_pays_the_requested_amount_and_blocks_a_second_refund() {
    let vf = VaultFixture::new();
    let f = &vf.f;
    let float = 3 * CAP;
    vf.fund_vault(float);

    let pact_id = vf.m0_pact_id(1);
    vf.m0_pay(CAP);
    let partial = CAP / 4;

    vf.vault.refund(&pact_id, &f.buyer, &partial, &f.now());
    assert_eq!(f.balance(&f.buyer), FUNDS - CAP + partial);
    assert_eq!(f.balance(&f.seller), CAP);
    assert_eq!(vf.vault_balance(), float - partial);

    let buyer_before = f.balance(&f.buyer);
    let seller_before = f.balance(&f.seller);
    let vault_before = vf.vault_balance();
    let escrow_before = f.escrow_balance();

    // The same payment_ref/idempotency key cannot be refunded twice, even for a smaller amount.
    assert_eq!(
        vf.vault
            .try_refund(&pact_id, &f.buyer, &(CAP / 8), &f.now()),
        Err(Ok(refund_vault::Error::AlreadyRefunded))
    );
    assert_eq!(f.balance(&f.buyer), buyer_before);
    assert_eq!(f.balance(&f.seller), seller_before);
    assert_eq!(vf.vault_balance(), vault_before);
    assert_eq!(f.escrow_balance(), escrow_before);
    assert_eq!(
        f.balance(&f.buyer) + f.balance(&f.seller) + vf.vault_balance() + f.escrow_balance(),
        FUNDS + float
    );
}

#[test]
fn m0_refund_one_stroop_short_fails_closed_without_touching_pact_escrow() {
    let vf = VaultFixture::new();
    let f = &vf.f;
    // Vault float is exactly one stroop below the requested refund.
    vf.fund_vault(CAP - 1);

    let m0_id = vf.m0_pact_id(1);
    vf.m0_pay(CAP);
    // A funded M2 pact holds its own CAP in the same token; it must not cover the shortfall.
    let m2_id = f.open(2);
    assert_eq!(f.escrow_balance(), CAP);
    assert_eq!(vf.vault_balance(), CAP - 1);

    let buyer_before = f.balance(&f.buyer);
    let seller_before = f.balance(&f.seller);
    let vault_before = vf.vault_balance();
    let escrow_before = f.escrow_balance();

    assert_eq!(
        vf.vault.try_refund(&m0_id, &f.buyer, &CAP, &f.now()),
        Err(Ok(refund_vault::Error::InsufficientFloat))
    );

    assert_eq!(f.balance(&f.buyer), buyer_before);
    assert_eq!(f.balance(&f.seller), seller_before);
    assert_eq!(vf.vault_balance(), vault_before);
    assert_eq!(f.escrow_balance(), escrow_before);
    assert_eq!(f.escrow_balance(), CAP, "pact escrow must stay intact");
    // The M2 pact is still healthy and can settle normally.
    f.verdict(&m2_id, Verdict::Allow, CAP);
    f.pact.settle(&m2_id, &CAP);
    assert_eq!(f.pact.get_pact(&m2_id).state, PactState::Settled);
}

#[test]
fn m0_refund_rejects_an_unauthorized_caller_and_moves_no_tokens() {
    let vf = VaultFixture::new();
    let f = &vf.f;
    let float = 3 * CAP;
    vf.fund_vault(float);
    let pact_id = vf.m0_pact_id(1);
    vf.m0_pay(CAP);

    let buyer_before = f.balance(&f.buyer);
    let seller_before = f.balance(&f.seller);
    let vault_before = vf.vault_balance();

    // Only the buyer signs the refund call. The vault requires the merchant's authorization.
    let invoke = MockAuthInvoke {
        contract: &vf.vault_id,
        fn_name: "refund",
        args: (pact_id.clone(), f.buyer.clone(), CAP, f.now()).into_val(&f.env),
        sub_invokes: &[],
    };
    f.env.mock_auths(&[MockAuth {
        address: &f.buyer,
        invoke: &invoke,
    }]);
    let result = vf.vault.try_refund(&pact_id, &f.buyer, &CAP, &f.now());
    assert!(
        result.is_err(),
        "refund must require the merchant's authorization: {result:?}"
    );

    assert_eq!(f.balance(&f.buyer), buyer_before);
    assert_eq!(f.balance(&f.seller), seller_before);
    assert_eq!(vf.vault_balance(), vault_before);
    assert_eq!(f.escrow_balance(), 0);
    assert_eq!(
        f.balance(&f.buyer) + f.balance(&f.seller) + vf.vault_balance() + f.escrow_balance(),
        FUNDS + float
    );
}

#[test]
fn refund_vault_and_pact_token_balances_remain_isolated_across_both_flows() {
    let vf = VaultFixture::new();
    let f = &vf.f;
    let float = 3 * CAP;
    vf.fund_vault(float);

    // Buyer pays for an off-chain M0 purchase and opens an M2 escrow with the same SAC.
    let m0_id = vf.m0_pact_id(1);
    vf.m0_pay(CAP);
    let m2_id = f.open(2);
    assert_eq!(f.balance(&f.buyer), FUNDS - 2 * CAP);
    assert_eq!(f.balance(&f.seller), CAP);
    assert_eq!(vf.vault_balance(), float);
    assert_eq!(f.escrow_balance(), CAP);

    // An M0 partial refund draws only from the vault.
    let m0_refund = CAP / 2;
    vf.vault.refund(&m0_id, &f.buyer, &m0_refund, &f.now());
    assert_eq!(f.balance(&f.buyer), FUNDS - 2 * CAP + m0_refund);
    assert_eq!(vf.vault_balance(), float - m0_refund);
    assert_eq!(f.escrow_balance(), CAP, "M0 refund must not move escrow");

    // An M2 settle draws only from the pact escrow.
    f.verdict(&m2_id, Verdict::Allow, CAP);
    let actual = CAP * 3 / 4;
    f.pact.settle(&m2_id, &actual);
    assert_eq!(f.balance(&f.seller), CAP + actual);
    assert_eq!(
        f.balance(&f.buyer),
        FUNDS - 2 * CAP + m0_refund + (CAP - actual)
    );
    assert_eq!(f.escrow_balance(), 0);
    assert_eq!(
        vf.vault_balance(),
        float - m0_refund,
        "M2 settle must not move the vault float"
    );
    assert_eq!(
        f.balance(&f.buyer) + f.balance(&f.seller) + vf.vault_balance() + f.escrow_balance(),
        FUNDS + float
    );
}
