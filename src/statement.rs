use std::borrow::Cow;

use crate::PreparedStatement;

pub enum Statement<'a> {
    Sql(Cow<'a, str>),
    Prepared(&'a mut PreparedStatement),
}

pub trait IntoStatement: private::Sealed {
    fn into_statement<'a>(self) -> Statement<'a>
    where
        Self: 'a;
}

mod private {
    use crate::PreparedStatement;

    pub trait Sealed {}

    impl Sealed for &mut PreparedStatement {}
    impl Sealed for &str {}
    impl Sealed for &&str {}
    impl Sealed for String {}
    impl Sealed for &String {}
}

impl IntoStatement for &mut PreparedStatement {
    fn into_statement<'a>(self) -> Statement<'a>
    where
        Self: 'a,
    {
        Statement::Prepared(self)
    }
}

impl IntoStatement for &str {
    fn into_statement<'a>(self) -> Statement<'a>
    where
        Self: 'a,
    {
        Statement::Sql(Cow::Borrowed(self))
    }
}

impl IntoStatement for &&str {
    fn into_statement<'a>(self) -> Statement<'a>
    where
        Self: 'a,
    {
        Statement::Sql(Cow::Borrowed(*self))
    }
}

impl IntoStatement for String {
    fn into_statement<'a>(self) -> Statement<'a>
    where
        Self: 'a,
    {
        Statement::Sql(Cow::Owned(self))
    }
}

impl IntoStatement for &String {
    fn into_statement<'a>(self) -> Statement<'a>
    where
        Self: 'a,
    {
        Statement::Sql(Cow::Borrowed(self))
    }
}
