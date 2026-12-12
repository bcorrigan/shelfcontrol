use serde::Serialize;
use tantivy::directory::error::OpenDirectoryError;
use tantivy::query::QueryParserError;
use tantivy::query::QueryParserError::*;
use tantivy::TantivyError;
use thiserror::Error;

// Error caused by client use e.g. search for non-existent field
#[derive(Serialize, Debug, Error)]
#[error("({name}, {msg})")]
pub struct ClientError {
	pub name: String,
	pub msg: String,
}

#[derive(Debug, Error)]
pub enum StoreError {
	#[error("Error with store:'{0}'")]
	DbError(String),
	#[error("Error initialising store:'{0}'")]
	InitError(String),
	#[error("Client Error: {0}")]
	ClientError(#[from] ClientError),
}

impl From<TantivyError> for StoreError {
	fn from(te: TantivyError) -> StoreError {
		StoreError::DbError(te.to_string())
	}
}

impl From<OpenDirectoryError> for StoreError {
	fn from(ode: OpenDirectoryError) -> StoreError {
		StoreError::DbError(ode.to_string())
	}
}

impl From<std::io::Error> for StoreError {
	fn from(ioe: std::io::Error) -> StoreError {
		StoreError::DbError(ioe.to_string())
	}
}

impl From<QueryParserError> for StoreError {
	fn from(qpe: QueryParserError) -> StoreError {
		StoreError::from(ClientError::from(qpe))
	}
}

impl From<QueryParserError> for ClientError {
	fn from(qpe: QueryParserError) -> ClientError {
		match qpe {
			ExpectedBool(_) => ClientError {
				name: "Expected a boolean".to_string(),
				msg: "Expected a boolean ie true or false".to_string(),
			},
			PhrasePrefixRequiresAtLeastTwoTerms { phrase: _, tokenizer: _ } => ClientError {
				name: "Phrase prefix error".to_string(),
				msg: "The phrase prefix requires at least two terms".to_string(),
			},
			UnsupportedQuery(_) => ClientError {
				name: "Unsupported query".to_string(),
				msg: "The query you supplied is not supported".to_string(),
			},
			IpFormatError(_) => ClientError {
				name: "IP Format Error".to_string(),
				msg: "Does not match an IP address.".to_string(),
			},
			SyntaxError(_) => ClientError {
				name: "Syntax Error".to_string(),
				msg: "There was a syntax error in the search string.".to_string(),
			},
			FieldDoesNotExist(s) => ClientError {
				name: "Field does not Exist".to_string(),
				msg: format!("You searched for a field that does not exist:{}", s),
			},
			ExpectedInt(_) => ClientError {
				name: "Expected Integer".to_string(),
				msg: "Search argument requires an integer.".to_string(),
			},
			ExpectedFloat(_) => ClientError {
				name: "Expected float".to_string(),
				msg: "Search argument requires a float.".to_string(),
			},
			ExpectedBase64(_) => ClientError {
				name: "Expected base64".to_string(),
				msg: "Search argument requires a base64.".to_string(),
			},
			AllButQueryForbidden => ClientError {
				name: "All But query forbidden".to_string(),
				msg: "Queries that only exclude (eg. \"-king\") are forbidden.".to_string(),
			},
			NoDefaultFieldDeclared => ClientError {
				name: "No field declared".to_string(),
				msg: "You must specify a field to query.".to_string(),
			},
			FieldNotIndexed(s) => ClientError {
				name: "Field unknown".to_string(),
				msg: format!("The field you searched for is unknown:{}", s),
			},
			UnknownTokenizer { tokenizer: _, field: _ } => ClientError {
				name: "Unknown Tokenizer".to_string(),
				msg: "The tokenizer for the given field is unknown".to_string(),
			},
			FieldDoesNotHavePositionsIndexed(s) => ClientError {
				name: "Field does not have positions indexed".to_string(),
				msg: format!("Field does not have positions indexed: {}", s),
			},
			RangeMustNotHavePhrase => ClientError {
				name: "Range must not have phrase".to_string(),
				msg: "Range must not have phrase".to_string(),
			},
			DateFormatError(_) => ClientError {
				name: "Date must have correct format".to_string(),
				msg: "Date must have correct format".to_string(),
			},
			FacetFormatError(_) => ClientError {
				name: "Facet must have correct format".to_string(),
				msg: "Facet must have correct format".to_string(),
			},
		}
	}
}
