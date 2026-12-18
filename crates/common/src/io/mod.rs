use std::io;

///////////////////////////////////////////////////////////////////////////////

pub fn io_none_if<T>(kind: io::ErrorKind, r: io::Result<T>) -> io::Result<Option<T>> {
    match r {
        Ok(x) => Ok(Some(x)),
        Err(e) if e.kind() == kind => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn io_ok_if(kind: io::ErrorKind, r: io::Result<()>) -> io::Result<()> {
    match r {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == kind => Ok(()),
        Err(e) => Err(e),
    }
}
