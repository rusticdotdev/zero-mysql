#[derive(Default)]
struct ResultSetRecorder {
    result_sets: Vec<(Vec<String>, usize)>,
}

impl BinaryResultSetHandler for ResultSetRecorder {
    fn no_result_set(&mut self, _ok: &OkPayload<'_>) -> Result<(), Error> {
        Ok(())
    }

    fn resultset_start(&mut self, cols: &[ColumnDefinition<'_>]) -> Result<(), Error> {
        let names = cols
            .iter()
            .map(|col| String::from_utf8_lossy(col.name_alias).to_lowercase())
            .collect();
        self.result_sets.push((names, 0));
        Ok(())
    }

    fn row(&mut self, _cols: &[ColumnDefinition<'_>], _row: BinaryRowPayload<'_>) -> Result<(), Error> {
        if let Some((_, num_rows)) = self.result_sets.last_mut() {
            *num_rows += 1;
        }
        Ok(())
    }

    fn resultset_end(&mut self, _eof: &OkPayload<'_>) -> Result<(), Error> {
        Ok(())
    }
}

fn supports_unit_results(is_mariadb: bool, server_version: &[u8]) -> bool {
    let server_version = String::from_utf8_lossy(server_version);
    let mut numbers = server_version
        .trim_start_matches("5.5.5-")
        .split('.')
        .map_while(|number| number.parse::<u32>().ok());
    let version = (
        numbers.next().unwrap_or_default(),
        numbers.next().unwrap_or_default(),
    );
    is_mariadb && version >= (11, 8)
}
