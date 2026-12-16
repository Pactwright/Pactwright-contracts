//! Deterministic fixture material for `pact` tests: token, parties, seeded keys and `OpenParams`
//! (ROADMAP XC-20, issue #144).
//!
//! A test that needs a funded escrow scenario repeats the same SAC deployment, minting, keypair
//! generation and `OpenParams` construction. `PactFixtureBuilder` owns that boilerplate and nothing
//! else: it produces the environment, the token, the party addresses, the verifier and meter keys for
//! a given seed, and the matching `OpenParams` / `VerdictAttestation` / signature set.
//!
//! It deliberately does *not* register the `pact` contract. The SDK's contract-registration impls are
//! compiled only inside the defining crate's test build, and importing built WASM here would make
//! `-p pactwright-testutils` depend on `scripts/build.sh` having run first. Registering the pact
//! remains one line in the test crate; everything around it comes from the builder.
//!
//! Every setter is permissive on purpose: an invalid `cap`, `unit_price`, or a reversed pair of
//! deadlines is carried through exactly as given, because a fixture that clamps would make the
//! rejection tests unwriteable. The contract is the guard
//! (`contracts/pact/src/test/edge_open_guards.rs`); the builder is the input.

use ed25519_dalek::{Signer, SigningKey};
use soroban_sdk::{
    testutils::{Address as _, Ledger as _},
    token::{StellarAssetClient, TokenClient},
    Address, BytesN, Env,
};

use pactwright_pact::{
    hashing, MeterTerms, Metering, OpenParams, Silence, UsageVoucher, Verdict, VerdictAttestation,
};

/// Ledger the builder starts an environment on, so deadline arithmetic reads well in a test.
pub const START_LEDGER: u32 = 1_000;
/// 1 USDC in stroops.
pub const DEFAULT_CAP: i128 = 10_000_000;
/// Buyer balance: many caps, so an `open` is not accidentally underfunded.
pub const DEFAULT_FUNDS: i128 = 100 * DEFAULT_CAP;
pub const DEFAULT_VERDICT_WINDOW: u32 = 120;
pub const DEFAULT_SETTLE_WINDOW: u32 = 720;
/// Stroops per metered unit in the default metered configuration.
pub const DEFAULT_UNIT_PRICE: i128 = 1_000;
/// Envelope hash committed in a verdict attestation unless a test overrides it.
pub const DEFAULT_ENVELOPE_SEED: u8 = 0xee;
/// Default verifier seed, and the buyer-side meter key seed for `metered()`.
pub const DEFAULT_VERIFIER_SEED: u8 = 7;
pub const DEFAULT_METER_SEED: u8 = 9;

/// The keypair for a seed. The seed is the whole identity, so a fixture is reproducible across runs.
pub fn signing_key(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

/// The raw ed25519 public key for a seed, without needing an `Env`.
pub fn public_bytes(seed: u8) -> [u8; 32] {
    signing_key(seed).verifying_key().to_bytes()
}

/// Public key bytes for seed 7. A change here means the seeded key derivation changed, which would
/// silently re-key every fixture and every pinned vector in the repo.
pub const PUBLIC_BYTES_SEED_07: [u8; 32] = [
    0xea, 0x4a, 0x6c, 0x63, 0xe2, 0x9c, 0x52, 0x0a, 0xbe, 0xf5, 0x50, 0x7b, 0x13, 0x2e, 0xc5, 0xf9,
    0x95, 0x47, 0x76, 0xae, 0xbe, 0xbe, 0x7b, 0x92, 0x42, 0x1e, 0xea, 0x69, 0x14, 0x46, 0xd2, 0x2c,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MeterSpec {
    None,
    Units { unit_price: i128, seed: u8 },
}

/// Builds the environment, token, parties, keys and parameters of a pact test scenario.
#[derive(Clone)]
pub struct PactFixtureBuilder {
    env: Env,
    admin: Address,
    buyer: Address,
    seller: Address,
    issuer: Address,
    token_address: Address,
    cap: i128,
    nonce: u64,
    condition_seed: u8,
    silence: Silence,
    meter: MeterSpec,
    verdict_at: Option<u32>,
    settle_at: Option<u32>,
    verifier_seed: u8,
    envelope_seed: u8,
}

impl Default for PactFixtureBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl PactFixtureBuilder {
    /// A fresh environment on `START_LEDGER` with a deployed token and a funded buyer.
    pub fn new() -> Self {
        Self::with_env(Env::default())
    }

    /// The same, on an environment the caller already set up. Auths are mocked; a test proving an
    /// authorization boundary replaces that with its own `env.mock_auths`.
    pub fn with_env(env: Env) -> Self {
        env.mock_all_auths();
        env.ledger().set_sequence_number(START_LEDGER);
        let admin = Address::generate(&env);
        let buyer = Address::generate(&env);
        let seller = Address::generate(&env);
        let issuer = Address::generate(&env);
        let sac = env.register_stellar_asset_contract_v2(issuer.clone());
        let token_address = sac.address();
        StellarAssetClient::new(&env, &token_address).mint(&buyer, &DEFAULT_FUNDS);
        PactFixtureBuilder {
            env,
            admin,
            buyer,
            seller,
            issuer,
            token_address,
            cap: DEFAULT_CAP,
            nonce: 1,
            condition_seed: 1,
            silence: Silence::Refund,
            meter: MeterSpec::None,
            verdict_at: None,
            settle_at: None,
            verifier_seed: DEFAULT_VERIFIER_SEED,
            envelope_seed: DEFAULT_ENVELOPE_SEED,
        }
    }

    pub fn env(&self) -> &Env {
        &self.env
    }

    /// A client for the configured token. Built on demand: the SDK client is not `Clone`.
    pub fn token(&self) -> TokenClient<'static> {
        TokenClient::new(&self.env, &self.token_address)
    }

    /// The token issuer, i.e. who can mint. Kept so a test can mint without redeploying.
    pub fn issuer(&self) -> &Address {
        &self.issuer
    }

    pub fn admin(&self) -> &Address {
        &self.admin
    }

    pub fn buyer(&self) -> &Address {
        &self.buyer
    }

    pub fn seller(&self) -> &Address {
        &self.seller
    }

    pub fn cap(mut self, cap: i128) -> Self {
        self.cap = cap;
        self
    }

    pub fn nonce(mut self, nonce: u64) -> Self {
        self.nonce = nonce;
        self
    }

    /// Seeds the 32-byte `condition_hash`, so one seed stands for one condition.
    pub fn condition_seed(mut self, seed: u8) -> Self {
        self.condition_seed = seed;
        self
    }

    pub fn silence(mut self, silence: Silence) -> Self {
        self.silence = silence;
        self
    }

    /// Absolute `verdict_deadline`. Overrides only that boundary, so a negative deadline test can
    /// move it past the settle deadline.
    pub fn verdict_deadline(mut self, ledger: u32) -> Self {
        self.verdict_at = Some(ledger);
        self
    }

    pub fn settle_deadline(mut self, ledger: u32) -> Self {
        self.settle_at = Some(ledger);
        self
    }

    /// Metered at the default price and buyer key.
    pub fn metered(self) -> Self {
        self.metered_with(DEFAULT_UNIT_PRICE, DEFAULT_METER_SEED)
    }

    /// Metering with a chosen price and buyer key.
    pub fn metered_with(mut self, unit_price: i128, seed: u8) -> Self {
        self.meter = MeterSpec::Units { unit_price, seed };
        self
    }

    pub fn unmetered(mut self) -> Self {
        self.meter = MeterSpec::None;
        self
    }

    /// The seed whose key the pact records as its verifier. Rotate by choosing another seed.
    pub fn verifier_seed(mut self, seed: u8) -> Self {
        self.verifier_seed = seed;
        self
    }

    pub fn envelope_seed(mut self, seed: u8) -> Self {
        self.envelope_seed = seed;
        self
    }

    pub fn parties(mut self, buyer: &Address, seller: &Address) -> Self {
        self.buyer = buyer.clone();
        self.seller = seller.clone();
        self
    }

    /// Mints `amount` to `who`. Additive, and independent of `cap` so an underfunded-buyer case is
    /// expressible by lowering funds rather than raising the cap.
    pub fn fund(self, who: &Address, amount: i128) -> Self {
        StellarAssetClient::new(&self.env, &self.token_address).mint(who, &amount);
        self
    }

    pub fn balance(&self, who: &Address) -> i128 {
        self.token().balance(who)
    }

    pub fn now(&self) -> u32 {
        self.env.ledger().sequence()
    }

    pub fn advance_to(&self, ledger: u32) {
        self.env.ledger().set_sequence_number(ledger);
    }

    pub fn condition_hash(&self) -> BytesN<32> {
        BytesN::from_array(&self.env, &[self.condition_seed; 32])
    }

    pub fn verifier_key(&self) -> SigningKey {
        signing_key(self.verifier_seed)
    }

    pub fn verifier_public_key(&self) -> BytesN<32> {
        BytesN::from_array(&self.env, &self.verifier_key().verifying_key().to_bytes())
    }

    /// The buyer-side meter key, or `None` for an unmetered scenario.
    pub fn meter_key(&self) -> Option<SigningKey> {
        match self.meter {
            MeterSpec::Units { seed, .. } => Some(signing_key(seed)),
            MeterSpec::None => None,
        }
    }

    /// The `OpenParams` to hand to `pact.open`, with each deadline resolved against the current
    /// ledger when it was not overridden.
    pub fn open_params(&self) -> OpenParams {
        let now = self.now();
        let meter = match self.meter {
            MeterSpec::None => Metering::None,
            MeterSpec::Units { unit_price, seed } => Metering::Units(MeterTerms {
                unit_price,
                meter_key: BytesN::from_array(&self.env, &public_bytes(seed)),
            }),
        };
        OpenParams {
            buyer: self.buyer.clone(),
            seller: self.seller.clone(),
            cap: self.cap,
            nonce: self.nonce,
            condition_hash: self.condition_hash(),
            meter,
            silence: self.silence,
            verdict_deadline: self.verdict_at.unwrap_or(now + DEFAULT_VERDICT_WINDOW),
            settle_deadline: self.settle_at.unwrap_or(now + DEFAULT_SETTLE_WINDOW),
        }
    }

    /// The id this scenario occupies under a given `pact` deployment (H-02 binds the id to it).
    pub fn pact_id(&self, pact: &Address) -> BytesN<32> {
        hashing::pact_id(
            &self.env,
            pact,
            &self.buyer,
            &self.seller,
            self.nonce,
            &self.condition_hash(),
        )
    }

    /// A verdict for `pact`, with this scenario's id and condition already filled in.
    pub fn attestation(
        &self,
        pact: &Address,
        verdict: Verdict,
        amount: i128,
    ) -> VerdictAttestation {
        VerdictAttestation {
            pact_id: self.pact_id(pact),
            condition_hash: self.condition_hash(),
            envelope_hash: BytesN::from_array(&self.env, &[self.envelope_seed; 32]),
            verdict,
            amount,
            issued_ledger: self.now(),
        }
    }

    /// The scenario verifier's signature over an attestation, using the digest `pact` recomputes.
    pub fn sign_verdict(&self, attestation: &VerdictAttestation) -> BytesN<64> {
        self.sign_verdict_with(&self.verifier_key(), attestation)
    }

    pub fn sign_verdict_with(
        &self,
        key: &SigningKey,
        attestation: &VerdictAttestation,
    ) -> BytesN<64> {
        let digest = hashing::verdict_message(&self.env, attestation).to_array();
        BytesN::from_array(&self.env, &key.sign(&digest).to_bytes())
    }

    /// The buyer's meter-key signature over a usage voucher; `None` if the scenario is unmetered.
    pub fn sign_usage(&self, pact_id: &BytesN<32>, units: u32) -> Option<BytesN<64>> {
        let key = self.meter_key()?;
        let voucher = UsageVoucher {
            pact_id: pact_id.clone(),
            units,
        };
        let digest = hashing::usage_message(&self.env, &voucher).to_array();
        Some(BytesN::from_array(&self.env, &key.sign(&digest).to_bytes()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::Signature;

    #[test]
    fn a_seed_always_produces_the_same_keypair() {
        let b = PactFixtureBuilder::new();
        for seed in [0u8, 1, 7, 9, 13, 255] {
            assert_eq!(
                public_bytes(seed),
                signing_key(seed).verifying_key().to_bytes()
            );
            assert_eq!(
                public_bytes(seed),
                b.clone()
                    .verifier_seed(seed)
                    .verifier_public_key()
                    .to_array()
            );
        }
        assert_ne!(
            public_bytes(7),
            public_bytes(8),
            "distinct seeds must diverge"
        );
        assert_ne!(public_bytes(7), public_bytes(6));
    }

    #[test]
    fn the_seeded_derivation_matches_a_pinned_public_key() {
        // Self-consistency alone would survive a wholesale change of key derivation; a fixed vector
        // would not.
        assert_eq!(public_bytes(DEFAULT_VERIFIER_SEED), PUBLIC_BYTES_SEED_07);
    }

    #[test]
    fn defaults_describe_a_valid_unmetered_refund_scenario() {
        let b = PactFixtureBuilder::new();
        let params = b.open_params();
        assert_eq!(b.now(), START_LEDGER);
        assert_eq!(params.cap, DEFAULT_CAP);
        assert!(params.cap > 0);
        assert_eq!(params.buyer, b.buyer().clone());
        assert_eq!(params.seller, b.seller().clone());
        assert_ne!(params.buyer, params.seller);
        assert_eq!(params.nonce, 1);
        assert_eq!(params.condition_hash.to_array(), [1u8; 32]);
        assert_eq!(params.meter, Metering::None);
        assert_eq!(params.silence, Silence::Refund);
        assert_eq!(
            params.verdict_deadline,
            START_LEDGER + DEFAULT_VERDICT_WINDOW
        );
        assert_eq!(params.settle_deadline, START_LEDGER + DEFAULT_SETTLE_WINDOW);
        assert!(params.verdict_deadline < params.settle_deadline);
        assert_eq!(b.balance(b.buyer()), DEFAULT_FUNDS);
        assert_eq!(b.balance(b.seller()), 0);
        assert_eq!(b.meter_key(), None);
        assert_eq!(
            b.verifier_public_key().to_array(),
            public_bytes(DEFAULT_VERIFIER_SEED)
        );
    }

    #[test]
    fn the_two_deadlines_are_overridden_independently() {
        let both = PactFixtureBuilder::new().verdict_deadline(5);
        assert_eq!(both.open_params().verdict_deadline, 5);
        assert_eq!(
            both.open_params().settle_deadline,
            START_LEDGER + DEFAULT_SETTLE_WINDOW
        );

        let settle_only = PactFixtureBuilder::new().settle_deadline(1_050);
        assert_eq!(
            settle_only.open_params().verdict_deadline,
            START_LEDGER + DEFAULT_VERDICT_WINDOW
        );
        assert_eq!(settle_only.open_params().settle_deadline, 1_050);

        // Reversed on purpose: `open` must refuse it, and a clamping builder could not express that.
        let reversed = PactFixtureBuilder::new()
            .verdict_deadline(2_000)
            .settle_deadline(1_500);
        assert!(reversed.open_params().verdict_deadline > reversed.open_params().settle_deadline);
    }

    #[test]
    fn unset_deadlines_resolve_against_the_ledger_the_builder_stands_on() {
        let b = PactFixtureBuilder::new();
        b.advance_to(START_LEDGER + 500);
        let params = b.open_params();
        assert_eq!(
            params.verdict_deadline,
            START_LEDGER + 500 + DEFAULT_VERDICT_WINDOW
        );
        assert_eq!(
            params.settle_deadline,
            START_LEDGER + 500 + DEFAULT_SETTLE_WINDOW
        );
        // An absolute override does not drift with the ledger.
        let fixed = PactFixtureBuilder::new().settle_deadline(1_050);
        fixed.advance_to(START_LEDGER + 500);
        assert_eq!(fixed.open_params().settle_deadline, 1_050);
    }

    #[test]
    fn metering_brings_its_own_key_and_price() {
        let b = PactFixtureBuilder::new().metered();
        let params = b.open_params();
        let Metering::Units(terms) = &params.meter else {
            panic!("expected metered params, got {:?}", params.meter);
        };
        assert_eq!(terms.unit_price, DEFAULT_UNIT_PRICE);
        assert_eq!(terms.meter_key.to_array(), public_bytes(DEFAULT_METER_SEED));
        assert_eq!(
            b.meter_key().unwrap().verifying_key().to_bytes(),
            public_bytes(DEFAULT_METER_SEED)
        );

        let custom = PactFixtureBuilder::new().metered_with(7, 21).open_params();
        let Metering::Units(terms) = &custom.meter else {
            panic!("expected metered params, got {:?}", custom.meter);
        };
        assert_eq!(terms.unit_price, 7);
        assert_eq!(terms.meter_key.to_array(), public_bytes(21));

        // Turning metering back off returns the scenario to the unmetered shape.
        let off = b.unmetered();
        assert_eq!(off.open_params().meter, Metering::None);
        assert_eq!(off.meter_key(), None);
    }

    #[test]
    fn invalid_amounts_are_carried_through_not_repaired() {
        for cap in [0i128, -1, -DEFAULT_CAP, i128::MIN] {
            assert_eq!(PactFixtureBuilder::new().cap(cap).open_params().cap, cap);
        }
        for price in [0i128, -1] {
            let params = PactFixtureBuilder::new()
                .metered_with(price, DEFAULT_METER_SEED)
                .open_params();
            let Metering::Units(terms) = &params.meter else {
                panic!("expected metered params, got {:?}", params.meter);
            };
            assert_eq!(terms.unit_price, price);
        }
        // The buyer stays funded even at an impossible cap: funding is a separate knob on purpose.
        let huge = PactFixtureBuilder::new().cap(i128::MAX);
        assert_eq!(huge.open_params().cap, i128::MAX);
        assert_eq!(huge.balance(huge.buyer()), DEFAULT_FUNDS);
    }

    #[test]
    fn a_scenario_is_reproducible_and_parties_can_be_replaced() {
        let b = PactFixtureBuilder::new()
            .cap(500)
            .nonce(9)
            .condition_seed(3);
        let again = b.clone();
        assert_eq!(b.open_params(), again.open_params());
        assert_eq!(b.pact_id(b.admin()), again.pact_id(again.admin()));

        let buyer = Address::generate(&b.env);
        let seller = Address::generate(&b.env);
        let moved = b.clone().parties(&buyer, &seller);
        assert_eq!(moved.open_params().buyer, buyer);
        assert_eq!(moved.open_params().seller, seller);
        assert_ne!(moved.pact_id(b.admin()), b.pact_id(b.admin()));
        assert_eq!(
            moved.open_params().cap,
            b.open_params().cap,
            "replacing the parties kept the rest of the scenario"
        );
    }

    #[test]
    fn the_pact_id_binds_the_deployment_party_nonce_and_condition() {
        let b = PactFixtureBuilder::new();
        let pact = Address::generate(&b.env);
        let other = Address::generate(&b.env);
        assert_eq!(b.pact_id(&pact), b.pact_id(&pact));
        assert_ne!(
            b.pact_id(&pact),
            b.pact_id(&other),
            "H-02 binds the id to the pact"
        );
        assert_ne!(b.pact_id(&pact), b.clone().nonce(2).pact_id(&pact));
        assert_ne!(b.pact_id(&pact), b.clone().condition_seed(2).pact_id(&pact));
        // Neither the amounts nor the policy are part of the id, so a re-open with the same identity
        // collides rather than silently forking into a second record.
        assert_eq!(b.pact_id(&pact), b.clone().cap(1).pact_id(&pact));
        assert_eq!(
            b.pact_id(&pact),
            b.clone().silence(Silence::Pay).metered().pact_id(&pact)
        );
    }

    #[test]
    fn verdict_and_usage_signatures_come_from_the_scenarios_own_keys() {
        let b = PactFixtureBuilder::new().metered();
        let pact = Address::generate(&b.env);
        let id = b.pact_id(&pact);

        let attestation = b.attestation(&pact, Verdict::Allow, DEFAULT_CAP);
        assert_eq!(attestation.pact_id, id);
        assert_eq!(attestation.condition_hash, b.condition_hash());
        assert_eq!(
            attestation.envelope_hash.to_array(),
            [DEFAULT_ENVELOPE_SEED; 32]
        );
        assert_eq!(attestation.issued_ledger, START_LEDGER);

        let digest = hashing::verdict_message(&b.env, &attestation).to_array();
        let signature = b.sign_verdict(&attestation);
        assert_eq!(
            signature,
            b.sign_verdict(&attestation),
            "signing is deterministic"
        );
        let raw = Signature::from_slice(&signature.to_array()).unwrap();
        assert!(b
            .verifier_key()
            .verifying_key()
            .verify_strict(&digest, &raw)
            .is_ok());
        // The meter key is a different identity: the same signature does not verify under it, so a
        // usage voucher can never pass as a verdict.
        assert!(b
            .meter_key()
            .unwrap()
            .verifying_key()
            .verify_strict(&digest, &raw)
            .is_err());

        let usage = b
            .sign_usage(&id, 2_500)
            .expect("metered scenario has a meter key");
        assert_eq!(
            usage,
            b.sign_usage(&id, 2_500).unwrap(),
            "usage signing is deterministic"
        );
        assert_ne!(usage, b.sign_usage(&id, 2_501).unwrap());
        let usage_digest = hashing::usage_message(
            &b.env,
            &UsageVoucher {
                pact_id: id.clone(),
                units: 2_500,
            },
        )
        .to_array();
        assert!(b
            .meter_key()
            .unwrap()
            .verifying_key()
            .verify_strict(
                &usage_digest,
                &Signature::from_slice(&usage.to_array()).unwrap()
            )
            .is_ok());
        assert_ne!(
            usage_digest, digest,
            "the two voucher domains are separated"
        );
        assert!(PactFixtureBuilder::new().sign_usage(&id, 2_500).is_none());
    }

    #[test]
    fn an_attestation_for_another_condition_or_ledger_is_a_different_signature() {
        let b = PactFixtureBuilder::new();
        let pact = Address::generate(&b.env);
        let signed = b.sign_verdict(&b.attestation(&pact, Verdict::Allow, DEFAULT_CAP));

        let other_condition = b.clone().condition_seed(2);
        let other_signed = other_condition.sign_verdict(&other_condition.attestation(
            &pact,
            Verdict::Allow,
            DEFAULT_CAP,
        ));
        assert_ne!(signed, other_signed);

        let other_amount = b.sign_verdict(&b.attestation(&pact, Verdict::Allow, DEFAULT_CAP / 2));
        assert_ne!(signed, other_amount, "the amount is bound into the message");
        let other_verdict = b.sign_verdict(&b.attestation(&pact, Verdict::Deny, DEFAULT_CAP));
        assert_ne!(
            signed, other_verdict,
            "the verdict is bound into the message"
        );

        // `cap` is a scenario knob, not an attestation field: the same amount signs identically.
        let resized = b.clone().cap(1);
        assert_eq!(
            resized.sign_verdict(&resized.attestation(&pact, Verdict::Allow, DEFAULT_CAP)),
            signed
        );

        b.advance_to(START_LEDGER + 40);
        let later = b.sign_verdict(&b.attestation(&pact, Verdict::Allow, DEFAULT_CAP));
        assert_ne!(signed, later, "issued_ledger is part of the signed message");
    }

    #[test]
    fn the_envelope_hash_is_a_separate_knob_from_the_condition() {
        let b = PactFixtureBuilder::new().envelope_seed(0x11);
        let pact = Address::generate(&b.env);
        let attestation = b.attestation(&pact, Verdict::Deny, 0);
        assert_eq!(attestation.envelope_hash.to_array(), [0x11; 32]);
        assert_eq!(attestation.condition_hash.to_array(), [1u8; 32]);
        assert_eq!(attestation.verdict, Verdict::Deny);
        assert_eq!(attestation.amount, 0);

        let signed = b.sign_verdict(&attestation);
        let digest = hashing::verdict_message(&b.env, &attestation).to_array();
        assert!(b
            .verifier_key()
            .verifying_key()
            .verify_strict(&digest, &Signature::from_slice(&signed.to_array()).unwrap())
            .is_ok());

        // A different envelope is a different message, so a receipt cannot be replayed under another
        // witness bundle.
        let other_envelope = b.clone().envelope_seed(0x22);
        let other_attestation = other_envelope.attestation(&pact, Verdict::Deny, 0);
        assert_ne!(
            hashing::verdict_message(&b.env, &other_attestation).to_array(),
            digest
        );
    }

    #[test]
    fn funding_a_party_is_additive_and_independent_of_the_cap() {
        let b = PactFixtureBuilder::new().cap(1);
        let stranger = Address::generate(&b.env);
        assert_eq!(b.balance(&stranger), 0);
        let b = b.fund(&stranger, DEFAULT_CAP).fund(&stranger, DEFAULT_CAP);
        assert_eq!(b.balance(&stranger), 2 * DEFAULT_CAP);
        assert_eq!(b.open_params().cap, 1, "funding did not touch the scenario");
        assert_eq!(b.token().balance(&stranger), 2 * DEFAULT_CAP);
    }
}
