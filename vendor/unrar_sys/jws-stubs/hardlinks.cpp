// John's Weapon Stash: stands in for UnRAR's hardlinks.cpp in Windows builds (see build.rs).
// Hard links in an archive aren't created, as where UnRAR can't create them.
bool ExtractHardlink(CommandData *Cmd,const std::wstring &NameNew,const std::wstring &NameExisting)
{
  return false;
}
