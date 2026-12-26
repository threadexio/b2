{
  ...
}:

{
  lib,
  ...
}:

let
  charAsHex = c: lib.fixedWidthString 2 "0" (lib.toHexString (lib.strings.charToInt c));
  charIsAlphanumeric = c: (lib.match "[a-zA-Z0-9]+" c) != null;

  escapePath =
    path:
    let

      state =
        lib.foldl
          (
            { s, prev }@state:
            c:
            if c == "/" then
              if (prev != null) && prev != "/" then
                {
                  s = s + "-";
                  prev = c;
                }
              else
                state
            else if c == "." then
              {
                s = s + "\\x${charAsHex c}";
                prev = c;
              }
            else if (charIsAlphanumeric c) || (c == ":") || (c == "_") then
              {
                s = s + c;
                prev = c;
              }
            else
              {
                s = s + "\\x${charAsHex c}";
                prev = c;
              }
          )
          {
            s = "";
            prev = null;
          }
          (lib.stringToCharacters path);
    in
    state.s;
in

{
  inherit
    escapePath
    ;
}
