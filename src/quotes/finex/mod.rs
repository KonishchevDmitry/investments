use std::collections::HashSet;
use std::io::Cursor;

use calamine::{Reader, Xlsx};
use reqwest::blocking::Client;

use crate::core::GenericResult;
#[cfg(test)] use crate::currency::Cash;
use crate::exchanges::Exchange;
use crate::formats::xls::{self, XlsTableRow, SheetReader, SheetParser, TableReader, SkipCell};
use crate::network::http;
use crate::types::Decimal;
use crate::util::{self, DecimalRestrictions};

use super::{SupportedExchange, QuotesMap, QuotesProvider};

// Temporary provider to workaround FinEx funds liquidation status (see https://finex-etf.ru/calc/nav)
pub struct Finex {
    url: Option<String>,
    client: Client,
}

impl Finex {
    pub fn new(url: Option<&str>) -> Finex {
        Finex {
            url: url.map(ToOwned::to_owned),
            client: Client::new(),
        }
    }
}

impl QuotesProvider for Finex {
    fn name(&self) -> String {
        s!("FinEx")
    }

    fn supports_stocks(&self) -> SupportedExchange {
        SupportedExchange::Some(Exchange::Moex)
    }

    fn get_quotes(&self, symbols: &[&str]) -> GenericResult<QuotesMap> {
        if !symbols.iter().cloned().any(is_finex_fund) {
            return Ok(QuotesMap::new());
        }

        let Some(base_url) = &self.url else {
            // https://api.finex-etf.ru/v1/fonds/nav.xlsx is not available anymore, so use a saved last observed version
            // of the file now.
            return get_quotes(include_bytes!("nav.xlsx"), symbols);
        };

        let url = format!("{base_url}/v1/fonds/nav.xlsx");
        Ok(http::send_request(&self.client, &url, None)
            .and_then(|response| get_quotes(&response.bytes()?, symbols))
            .map_err(|e| format!("Failed to get quotes from {url}: {e}"))?)
    }
}

fn is_finex_fund(symbol: &str) -> bool {
    matches!(symbol, "FXBC"|"FXCN"|"FXDE"|"FXDM"|"FXEM"|"FXES"|"FXFA"|"FXGD"|"FXIM"|"FXIP"|"FXIT"|"FXKZ"|"FXMM"|"FXRD"|"FXRE"|"FXRL"|"FXRU"|"FXRW"|"FXTB"|"FXTP"|"FXUS"|"FXWO")
}

struct QuotesParser {
}

impl SheetParser for QuotesParser {
}

#[derive(XlsTableRow)]
struct QuotesRow {
    #[column(name="ticker")]
    symbol: String,
    #[column(name="date")]
    _date: SkipCell,
    #[column(name="currency")]
    currency: String,
    #[column(name="value")]
    price: Decimal,
}

impl TableReader for QuotesRow {
}

fn get_quotes(data: &[u8], symbols: &[&str]) -> GenericResult<QuotesMap> {
    let parser = Box::new(QuotesParser {});

    let mut sheets = Xlsx::new(Cursor::new(data))?.worksheets();
    if sheets.len() != 1 {
        return Err!("The workbook has an unexpected sheet count: {}", sheets.len());
    }
    let mut reader = SheetReader::new(sheets.pop().unwrap().1, parser);

    let mut quotes = QuotesMap::new();
    let symbols: HashSet<&str> = HashSet::from_iter(symbols.iter().copied());

    for quote in xls::read_table::<QuotesRow>(&mut reader)? {
        if !symbols.contains(quote.symbol.as_str()) {
            continue;
        }

        let price = util::validate_named_cash(
            "price", &quote.currency, quote.price,
            DecimalRestrictions::StrictlyPositive)?;

        quotes.insert(quote.symbol, price);
    }

    Ok(quotes)
}

#[cfg(test)]
mod tests {
    use mockito::{Server, Mock};
    use super::*;

    #[test]
    fn quotes() {
        let mut server = Server::new();
        let client = Finex::new(Some(&server.url()));
        let _mock = mock_response(&mut server);

        let mut quotes = QuotesMap::new();
        quotes.insert(s!("FXUS"), Cash::new("USD", dec!(0.721485)));
        quotes.insert(s!("FXDE"), Cash::new("EUR", dec!(0.305032)));
        assert_eq!(client.get_quotes(&["FXUS", "FXDE", "UNKNOWN"]).unwrap(), quotes);
    }

    fn mock_response(server: &mut Server) -> Mock {
        server.mock("GET", "/v1/fonds/nav.xlsx")
            .with_status(200)
            .with_header("Content-Type", "application/xlsx; charset=utf-8")
            .with_body(include_bytes!("testdata/nav.xlsx").as_slice())
            .create()
    }
}