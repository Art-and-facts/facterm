# Royal TS fixtures

All files here are SYNTHESIZED for the tests; none is a real Royal TS
document. Addresses are RFC 5737 ranges and `example.com`.

* `document.rtsz`: plain XML shaped like a real Royal TS for Windows
  backup document examined during development (UTF-8 BOM, CRLF,
  `<RTSZDocument>`, flat objects linked by `ParentID`, values as child
  elements). Elements not present in that real file (`RoyalSSHConnection`,
  `RoyalVNCConnection`, `RoyalWebConnection`, `RoyalCredential`,
  `RoyalSecureGateway`, `RoyalAppConnection`, `RoyalToDo` and their
  properties) follow the official object model documentation
  (docs.royalapps.com, scripting/objects). `CredentialPassword` values are
  meaningless base64 placeholders, not real Royal TS encryption.
* `zipped.rtsz` / `gzipped.rtsz`: the same document in a ZIP (entry
  `Document.rtsz`) and gzip wrapper. Whether Royal TS writes such wrappers is
  inferred from other open-source importers, not verified.
* `truncated.rtsz`, `other-root.rtsz`, `encrypted.rtsz` (random bytes, as a
  stand-in for a document saved with "Encrypt complete file"): invalid inputs.
* `sample.rjson`: RoyalJSON following the official rJSON documentation
  (docs.royalapps.com/r2023/scripting/rjson), including lower-case property
  names, `Path`, nesting, credentials by ID and name, and plain-text
  passwords. `truncated.rjson`, `no-objects.json`: invalid inputs.
