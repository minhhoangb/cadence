use super::FinanceError;
use rust_decimal::{prelude::ToPrimitive, Decimal, RoundingStrategy};

pub fn parse_money(value: &str) -> Result<i64, FinanceError> {
    let amount = value
        .parse::<i64>()
        .map_err(|_| FinanceError::invalid("Money must be an int64 VND string."))?;
    if amount.to_string() != value {
        return Err(FinanceError::invalid(
            "Money must be a canonical integer string.",
        ));
    }
    Ok(amount)
}

pub fn parse_decimal(value: &str) -> Result<Decimal, FinanceError> {
    let amount = Decimal::from_str_exact(value)
        .map_err(|_| FinanceError::invalid("Decimal exceeds the supported precision."))?;
    if amount.normalize().to_string() != value {
        return Err(FinanceError::invalid(
            "Decimal must be a canonical decimal string without exponents.",
        ));
    }
    Ok(amount)
}

pub fn round_money(value: Decimal) -> Result<i64, FinanceError> {
    value
        .round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero)
        .to_i64()
        .ok_or_else(|| FinanceError::invalid("Rounded money exceeds int64 VND."))
}
