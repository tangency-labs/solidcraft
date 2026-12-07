//! The refusal Form's coordinate maths gives. Its words are the ones solidcore's `InvalidInput`
//! gave for the same input before this maths moved here, so a message a user sees is unchanged.

/// Form coordinate maths refused its input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{operation}: invalid input: {reason}")]
pub struct FormRefusal {
    /// The operation that refused, as "Form subdivision".
    pub operation: &'static str,
    /// Why.
    pub reason: &'static str,
}

impl FormRefusal {
    pub(crate) const fn new(operation: &'static str, reason: &'static str) -> Self {
        Self { operation, reason }
    }
}

pub(crate) type Result<T> = std::result::Result<T, FormRefusal>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_are_the_kernels_invalid_input_words() {
        assert_eq!(
            FormRefusal::new("Form subdivision", "centroid is not finite").to_string(),
            "Form subdivision: invalid input: centroid is not finite"
        );
    }
}
