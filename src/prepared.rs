use crate::error::{Error, Result};
use crate::protocol::command::{ColumnDefinition, ColumnDefinitions};

pub struct PreparedStatement {
    id: u32,
    num_params: u16,
    client_connection_id: u64,
    column_definitions: Option<ColumnDefinitions>,
}

impl PreparedStatement {
    pub fn new(id: u32, num_params: u16, client_connection_id: u64) -> Self {
        PreparedStatement {
            id,
            num_params,
            client_connection_id,
            column_definitions: None,
        }
    }

    pub(crate) fn check_client_connection_id(&self, client_connection_id: u64) -> Result<()> {
        match self.client_connection_id == client_connection_id {
            true => Ok(()),
            false => Err(Error::InvalidUsage(
                "prepared statement was created by another connection or before the connection was reset"
                    .into(),
            )),
        }
    }

    pub(crate) fn check_num_params(&self, num_params: usize) -> Result<()> {
        match usize::from(self.num_params) == num_params {
            true => Ok(()),
            false => Err(Error::InvalidUsage(format!(
                "prepared statement expects {} parameters, got {num_params}",
                self.num_params
            ))),
        }
    }

    pub fn id(&self) -> u32 {
        self.id
    }

    pub fn column_definitions<'a>(&'a self) -> Option<&'a [ColumnDefinition<'a>]> {
        self.column_definitions.as_ref().map(|v| v.definitions())
    }

    pub fn set_column_definitions(&mut self, column_definitions: ColumnDefinitions) {
        self.column_definitions = Some(column_definitions);
    }
}
