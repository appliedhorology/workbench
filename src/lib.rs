//! Reconcile a supplier receipt against the costs assigned to individual builds.
//!
//! Amounts are integer minor units in the receipt's currency. Keep amounts from
//! different currencies separate. The caller maps each row to its build record.

use std::cmp::Reverse;
use std::fmt;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Adjustments {
    pub shipping: u64,
    pub tax: u64,
    /// A positive amount to subtract.
    pub discount: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Receipt {
    /// The amount actually charged, copied independently from the receipt.
    pub charged: u64,
    pub adjustments: Adjustments,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildCost {
    pub parts: u64,
    pub adjustments: Adjustments,
    pub total: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CostError {
    NoBuilds,
    WrongNumberOfShares,
    AmountTooLarge,
    ReceiptMismatch { charged: u64, calculated: u128 },
    AdjustmentsMismatch,
    NegativeReceipt,
    NegativeBuild { index: usize },
}

impl fmt::Display for CostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoBuilds => write!(f, "Add at least one build to split this receipt."),
            Self::WrongNumberOfShares => write!(f, "Enter one set of adjustments per build."),
            Self::AmountTooLarge => write!(f, "An amount exceeds the supported range."),
            Self::ReceiptMismatch {
                charged,
                calculated,
            } => write!(
                f,
                "The recorded amounts total {calculated} minor units. The receipt shows {charged}."
            ),
            Self::AdjustmentsMismatch => {
                write!(
                    f,
                    "The shares must match the receipt's shipping, tax, and discount."
                )
            }
            Self::NegativeReceipt => write!(f, "The discount exceeds the receipt's gross amount."),
            Self::NegativeBuild { index } => {
                write!(
                    f,
                    "The discount exceeds the gross amount for build {}.",
                    index + 1
                )
            }
        }
    }
}

impl std::error::Error for CostError {}

impl Receipt {
    /// Split shipping and tax by parts subtotal, and discount by the resulting
    /// gross cost. Use equal shares when all weights are zero. Award leftover
    /// minor units to the largest fractional shares, using row order for ties.
    pub fn split(self, parts: &[u64]) -> Result<Vec<BuildCost>, CostError> {
        let (parts_total, gross_total) = self.verify(parts)?;
        let shipping = prorate(self.adjustments.shipping, parts, parts_total);
        let tax = prorate(self.adjustments.tax, parts, parts_total);

        let gross: Vec<_> = parts
            .iter()
            .zip(&shipping)
            .zip(&tax)
            .map(|((&parts, &shipping), &tax)| parts + shipping + tax)
            .collect();
        let discount = prorate(self.adjustments.discount, &gross, gross_total);
        let shares: Vec<_> = shipping
            .into_iter()
            .zip(tax)
            .zip(discount)
            .map(|((shipping, tax), discount)| Adjustments {
                shipping,
                tax,
                discount,
            })
            .collect();

        self.reconcile_shares(parts, &shares)
    }

    /// Verify edited shares and return the resulting costs in input order.
    pub fn split_manually(
        self,
        parts: &[u64],
        shares: &[Adjustments],
    ) -> Result<Vec<BuildCost>, CostError> {
        self.verify(parts)?;
        self.reconcile_shares(parts, shares)
    }

    fn verify(self, parts: &[u64]) -> Result<(u64, u64), CostError> {
        if parts.is_empty() {
            return Err(CostError::NoBuilds);
        }

        let parts_total: u128 = parts.iter().copied().map(u128::from).sum();
        let gross =
            parts_total + u128::from(self.adjustments.shipping) + u128::from(self.adjustments.tax);
        let calculated = gross
            .checked_sub(u128::from(self.adjustments.discount))
            .ok_or(CostError::NegativeReceipt)?;

        if calculated != u128::from(self.charged) {
            return Err(CostError::ReceiptMismatch {
                charged: self.charged,
                calculated,
            });
        }

        // Bounding the receipt gross also bounds each build's gross and each weight.
        let gross = u64::try_from(gross).map_err(|_| CostError::AmountTooLarge)?;
        Ok((parts_total as u64, gross))
    }

    fn reconcile_shares(
        self,
        parts: &[u64],
        shares: &[Adjustments],
    ) -> Result<Vec<BuildCost>, CostError> {
        if shares.len() != parts.len() {
            return Err(CostError::WrongNumberOfShares);
        }

        let (shipping, tax, discount) =
            shares
                .iter()
                .fold((0_u128, 0_u128, 0_u128), |totals, share| {
                    (
                        totals.0 + u128::from(share.shipping),
                        totals.1 + u128::from(share.tax),
                        totals.2 + u128::from(share.discount),
                    )
                });
        if (shipping, tax, discount)
            != (
                u128::from(self.adjustments.shipping),
                u128::from(self.adjustments.tax),
                u128::from(self.adjustments.discount),
            )
        {
            return Err(CostError::AdjustmentsMismatch);
        }

        parts
            .iter()
            .zip(shares)
            .enumerate()
            .map(|(index, (&parts, &adjustments))| {
                let gross = parts + adjustments.shipping + adjustments.tax;
                let total = gross
                    .checked_sub(adjustments.discount)
                    .ok_or(CostError::NegativeBuild { index })?;
                Ok(BuildCost {
                    parts,
                    adjustments,
                    total,
                })
            })
            .collect()
    }
}

fn prorate(amount: u64, weights: &[u64], weight_total: u64) -> Vec<u64> {
    let mut remaining = amount;
    let mut remainders = Vec::with_capacity(weights.len());
    let mut shares = Vec::with_capacity(weights.len());

    for (index, &weight) in weights.iter().enumerate() {
        let (weight, weight_total) = if weight_total == 0 {
            (1, weights.len() as u64)
        } else {
            (weight, weight_total)
        };
        let product = u128::from(amount) * u128::from(weight);
        let divisor = u128::from(weight_total);
        let share = (product / divisor) as u64;
        let remainder = product % divisor;
        remaining -= share;
        shares.push(share);
        remainders.push((Reverse(remainder), index));
    }

    remainders.sort_unstable();
    for &(_, index) in remainders.iter().take(remaining as usize) {
        shares[index] += 1;
    }

    shares
}
