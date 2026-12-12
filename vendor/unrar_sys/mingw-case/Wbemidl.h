/* Added for John's Weapon Stash: UnRAR includes <Wbemidl.h>, but MinGW-w64 names the header
   wbemidl.h, which a case-sensitive file system (building on Linux) doesn't find. */
#include_next <wbemidl.h>
