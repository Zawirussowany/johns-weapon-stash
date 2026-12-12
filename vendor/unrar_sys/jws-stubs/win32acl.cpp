// John's Weapon Stash: stands in for UnRAR's win32acl.cpp in Windows builds (see build.rs).
// NTFS permissions stored in an archive aren't restored (UnRAR only does it when asked to anyway).
#ifndef SFX_MODULE
void ExtractACL20(Archive &Arc,const std::wstring &FileName)
{
}
#endif


void ExtractACL(Archive &Arc,const std::wstring &FileName)
{
}


bool SetPrivilege(LPCTSTR PrivName)
{
  return false;
}
