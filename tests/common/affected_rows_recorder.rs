#[derive(Default)]
struct AffectedRowsRecorder {
    affected_rows: Vec<u64>,
}

impl BinaryResultSetHandler for AffectedRowsRecorder {
    fn no_result_set(&mut self, ok: OkPayloadBytes) -> Result<(), Error> {
        self.affected_rows
            .push(OkPayload::try_from(ok)?.affected_rows);
        Ok(())
    }

    fn resultset_start(&mut self, _cols: &[ColumnDefinition<'_>]) -> Result<(), Error> {
        Ok(())
    }

    fn row(&mut self, _cols: &[ColumnDefinition<'_>], _row: BinaryRowPayload<'_>) -> Result<(), Error> {
        Ok(())
    }

    fn resultset_end(&mut self, _eof: OkPayloadBytes) -> Result<(), Error> {
        Ok(())
    }
}
