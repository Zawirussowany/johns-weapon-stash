// John's Weapon Stash: stands in for UnRAR's win32lnk.cpp in Windows builds (see build.rs).
// Symbolic links and junctions in an archive aren't created, as where UnRAR can't create them.
bool CreateReparsePoint(CommandData *Cmd,const wchar *Name,FileHeader *hd)
{
  return false;
}
