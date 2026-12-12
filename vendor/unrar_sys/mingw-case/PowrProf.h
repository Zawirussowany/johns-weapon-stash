/* Added for John's Weapon Stash: UnRAR includes <PowrProf.h>, but MinGW-w64 names the header
   powrprof.h, which a case-sensitive file system (building on Linux) doesn't find. */
#include_next <powrprof.h>
