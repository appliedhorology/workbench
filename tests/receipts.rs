use workbench_costing::{Adjustments, BuildCost, CostError, Receipt};

const SHARED_ORDER: Receipt = Receipt {
    charged: 10_377,
    adjustments: Adjustments {
        shipping: 499,
        tax: 728,
        discount: 850,
    },
};

#[test]
fn shared_order_reconciles_to_the_amount_charged() {
    let costs = SHARED_ORDER.split(&[6_500, 3_500]).unwrap();

    assert_eq!(
        costs,
        [
            BuildCost {
                parts: 6_500,
                adjustments: Adjustments {
                    shipping: 324,
                    tax: 473,
                    discount: 552,
                },
                total: 6_745,
            },
            BuildCost {
                parts: 3_500,
                adjustments: Adjustments {
                    shipping: 175,
                    tax: 255,
                    discount: 298,
                },
                total: 3_632,
            },
        ]
    );
    assert_eq!(
        costs.iter().map(|cost| cost.total).sum::<u64>(),
        SHARED_ORDER.charged
    );
}

#[test]
fn rounding_awards_leftover_cents_in_stable_order() {
    let receipt = Receipt {
        charged: 5,
        adjustments: Adjustments {
            shipping: 2,
            ..Adjustments::default()
        },
    };
    let costs = receipt.split(&[1, 1, 1]).unwrap();
    assert_eq!(
        costs.iter().map(|cost| cost.total).collect::<Vec<_>>(),
        [2, 2, 1]
    );
}

#[test]
fn zero_parts_cost_uses_equal_weights() {
    let receipt = Receipt {
        charged: 1,
        adjustments: Adjustments {
            shipping: 3,
            discount: 2,
            ..Adjustments::default()
        },
    };
    let costs = receipt.split(&[0, 0]).unwrap();
    assert_eq!(costs[0].adjustments.shipping, 2);
    assert_eq!(costs[1].adjustments.shipping, 1);
    assert_eq!(costs[0].total + costs[1].total, 1);
}

#[test]
fn manual_splits_preserve_each_receipt_component() {
    let shares = [SHARED_ORDER.adjustments, Adjustments::default()];
    let costs = SHARED_ORDER
        .split_manually(&[6_500, 3_500], &shares)
        .unwrap();
    assert_eq!(costs[0].total, 6_877);
    assert_eq!(costs[1].total, 3_500);

    let swapped = Adjustments {
        shipping: 498,
        tax: 729,
        discount: 850,
    };
    assert_eq!(
        SHARED_ORDER.split_manually(&[6_500, 3_500], &[swapped, Adjustments::default()]),
        Err(CostError::AdjustmentsMismatch)
    );
}

#[test]
fn incomplete_receipt_and_overcredited_build_are_rejected() {
    assert_eq!(
        SHARED_ORDER.split(&[6_500, 3_499]),
        Err(CostError::ReceiptMismatch {
            charged: 10_377,
            calculated: 10_376,
        })
    );

    let shares = [
        Adjustments {
            discount: 0,
            ..SHARED_ORDER.adjustments
        },
        Adjustments {
            discount: 850,
            ..Adjustments::default()
        },
    ];
    assert_eq!(
        SHARED_ORDER.split_manually(&[10_000, 0], &shares),
        Err(CostError::NegativeBuild { index: 1 })
    );
}

#[test]
fn allocation_handles_large_amounts_without_wrapping() {
    let receipt = Receipt {
        charged: u64::MAX,
        adjustments: Adjustments {
            shipping: u64::MAX / 2,
            ..Adjustments::default()
        },
    };
    let costs = receipt.split(&[u64::MAX / 2, 1]).unwrap();
    assert_eq!(costs[0].total + costs[1].total, u64::MAX);
    assert_eq!(costs[1].total, 2);
}
