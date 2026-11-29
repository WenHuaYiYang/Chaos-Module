#!/usr/bin/env python3
"""Production C resource installer against the host VFS; no firmware emulation."""
import struct,zlib,unittest,shutil
from test_chaos_connect import ConnectTests,path
class PackageTests(ConnectTests):
 def setUp(self):
  super().setUp();shutil.rmtree(self.root/'data/chaos',ignore_errors=True)
  self.c.cc_test_android(1,0,1);self.c.cc_test_install_policy(2);self.request(1,b'CCA1')
 def begin(self,name='测试',kind=1,files=None,crc_delta=0):
  self.files=files or [('font.ttf',b'\0\1\0\0\0\1'+bytes(6)+b'head'+bytes(4)+struct.pack('>II',28,16)+bytes(16))]
  raw=name.encode();meta=bytes((kind,len(raw)))+raw+struct.pack('<HI',len(self.files),sum(len(b)for _,b in self.files))
  crc=zlib.crc32(meta)
  for nm,b in self.files:crc=zlib.crc32(path(nm)+struct.pack('<II',len(b),zlib.crc32(b))+b,crc)
  status,b=self.request(0x60,meta+struct.pack('<I',crc^crc_delta));self.assertEqual(status,0)
  self.token=struct.unpack_from('<I',b)[0];return b[4]
 def decide(self,allow=1):
  self.c.cc_test_decide(self.token,allow);self.c.cc_files_tick(100)
  status,b=self.request(0x61,struct.pack('<I',self.token));self.assertEqual(status,0);return b[4]
 def send_files(self,corrupt=False):
  for nm,b in self.files:
   status,_=self.request(0x62,struct.pack('<I',self.token)+path(nm)+struct.pack('<II',len(b),zlib.crc32(b)));self.assertEqual(status,0)
   for at in range(0,len(b),2048):self.assertEqual(self.request(0x63,struct.pack('<II',self.token,at)+b[at:at+2048])[0],0)
   if corrupt:self.c.cc_test_fault(0,17)
   self.assertEqual(self.request(0x64,struct.pack('<I',self.token))[0],0)
 def commit(self):return self.request(0x65,struct.pack('<I',self.token))[0]
 def test_font_requires_named_consent_and_no_write_or_nsh_permission(self):
  self.assertEqual(self.begin(),1);self.assertTrue(self.c.cc_test_state()&(1<<9));self.assertEqual(self.c.cc_test_token(),self.token)
  self.assertEqual(self.request(0x62,struct.pack('<I',self.token)+path('font.ttf')+struct.pack('<II',1,0))[0],3)
  # Rejection of premature writes aborts that task: start a fresh request.
  self.assertEqual(self.begin(),1);self.assertEqual(self.decide(),2);self.send_files();self.assertEqual(self.commit(),0)
  root=self.root/'data/chaos/font';self.assertEqual((root/'st1.ttf').read_bytes(),self.files[0][1]);self.assertEqual((root/'index.txt').read_bytes()[:16],b'01 '+ '测试'.encode()+b' '*6+b'\n')
 def test_icons_install_all_files_then_publish_index(self):
  self.begin('TestIcons',2,[('app.bin',b'\x19'+bytes(64)),('foo.bin',b'\x19'+bytes(65536))]);self.decide()
  self.c.cc_test_fault(17,0);self.send_files();self.assertFalse((self.root/'data/chaos/icons/index.txt').exists())
  self.assertEqual(self.commit(),0);root=self.root/'data/chaos/icons';self.assertEqual((root/'01/foo.bin').read_bytes(),self.files[1][1]);self.assertFalse(list(root.glob('.ccnp-*')))
 def test_reject_timeout_cancel_and_connection_loss_leave_no_public_resources(self):
  self.begin();self.assertEqual(self.decide(2),3);self.assertFalse((self.root/'data/chaos/font').exists())
  self.begin();
  for now in range(10100,60101,10000):self.c.cc_test_time(now);self.request(0x30)
  self.assertEqual(self.request(0x61,struct.pack('<I',self.token))[1][4],4)
  self.c.cc_test_time(100);self.request(1,b'CCA1');self.begin();self.decide();self.send_files();self.c.cc_files_reset()
  root=self.root/'data/chaos/font';self.assertFalse((root/'index.txt').exists());self.assertFalse(list(root.glob('.ccnp-*')))
 def test_crc_and_rename_failure_keep_existing_resources(self):
  self.begin('first');self.decide();self.send_files();self.assertEqual(self.commit(),0)
  root=self.root/'data/chaos/font';old=(root/'index.txt').read_bytes()
  self.begin('second',crc_delta=1);self.decide();self.send_files();self.assertEqual(self.commit(),10);self.assertEqual((root/'index.txt').read_bytes(),old)
  self.begin('second');self.decide();self.send_files();self.c.cc_test_fault(0,17);self.assertEqual(self.commit(),9);self.c.cc_test_fault(0,0)
  self.assertEqual((root/'index.txt').read_bytes(),old);self.assertTrue((root/'st1.ttf').exists());self.assertFalse((root/'st2.ttf').exists())
 def test_revocation_stale_token_paths_and_policy_files(self):
  self.begin();self.decide();old=self.token;self.send_files();self.c.cc_test_install_policy(1);self.request(0x30)
  self.assertEqual(self.commit(),3);self.c.cc_test_install_policy(2)
  self.begin(files=[('../escape',b'data')]);self.decide();self.assertEqual(self.request(0x62,struct.pack('<I',self.token)+path('../escape')+struct.pack('<II',4,0))[0],1)
  self.assertEqual(self.request(0x66,struct.pack('<I',old))[0],11)
  self.c.cc_test_android(1,0,63)
  for nm in ['/data/chaos/connect-install.cfg','/data/chaos/connect-install.tmp']:
   self.assertEqual(self.open_write(nm,5)[0],3)
 def test_duplicate_name_full_index_and_concurrent_local_change(self):
  self.begin('first');self.decide();self.send_files();self.assertEqual(self.commit(),0)
  self.begin('first');self.decide();nm,b=self.files[0];self.assertEqual(self.request(0x62,struct.pack('<I',self.token)+path(nm)+struct.pack('<II',len(b),zlib.crc32(b)))[0],4)
  self.begin('second');self.decide();self.send_files();root=self.root/'data/chaos/font';changed=b' '*128;(root/'index.txt').write_bytes(changed)
  self.assertEqual(self.commit(),8);self.assertEqual((root/'index.txt').read_bytes(),changed)
  full=b''.join(('%02d %-12s\n'%(i,'pack%d'%i)).encode()for i in range(1,9));self.assertEqual(len(full),128);(root/'index.txt').write_bytes(full)
  self.begin('third');self.decide();nm,b=self.files[0]
  self.assertEqual(self.request(0x62,struct.pack('<I',self.token)+path(nm)+struct.pack('<II',len(b),zlib.crc32(b)))[0],7)
 def test_all_256_icon_records_are_accepted_without_overflow(self):
  files=[('icon%03d.bin'%i,b'\x19'+bytes(12))for i in range(256)]
  self.begin('AllIcons',2,files);self.decide();self.send_files();self.assertEqual(self.commit(),0)
  self.assertEqual(len(list((self.root/'data/chaos/icons/01').glob('*.bin'))),256)

 # ===== kind=3: 插件包 =====
 # 这里覆盖的是"COMMIT 阶段的入口文件校验"。它一度只认 .cxb, 于是原生插件
 # (入口是 .ko) 在 0x65 必然被拒成 CCF_ST_BAD —— 手机端看到的就是
 # CcException(op:0x65, BAD), 而前面 0x60..0x64 全部成功, 非常难查。
 def _plugin(self,name,kind,files):
  """走完整流程, 返回 commit 的状态码。"""
  self.begin(name,3,files);self.decide();self.send_files();return self.commit()
 def test_native_plugin_with_ko_entry_commits(self):
  cfg=b'id=demoplug\nname=\xe6\xbc\x94\xe7\xa4\xba\nkind=native\nentry=plugin.ko\ngranted=0\nevents=0\n'
  ko=b'\x7fELF\x01\x01\x01'+bytes(32)
  self.assertEqual(self._plugin('demoplug',3,[('plugin.cfg',cfg),('plugin.ko',ko)]),0)
  root=self.root/'data/chaos/plugins/01'
  self.assertEqual((root/'plugin.ko').read_bytes(),ko)
  self.assertEqual((root/'plugin.cfg').read_bytes(),cfg)
 def test_vm_plugin_with_cxb_entry_commits(self):
  cfg=b'id=demo\nname=demo\nkind=vm\nentry=main.cxb\ngranted=0\nevents=0\n'
  cxb=b'CXB1'+bytes(12)
  self.assertEqual(self._plugin('demo',3,[('plugin.cfg',cfg),('main.cxb',cxb)]),0)
  root=self.root/'data/chaos/plugins/01'
  self.assertEqual((root/'main.cxb').read_bytes(),cxb)
 def test_native_plugin_missing_ko_is_rejected(self):
  # 清单说 native, 但只投了 .cxb: 入口对不上, 必须拒。
  cfg=b'id=x\nname=x\nkind=native\nentry=plugin.ko\ngranted=0\nevents=0\n'
  self.assertEqual(self._plugin('x',3,[('plugin.cfg',cfg),('main.cxb',b'CXB1'+bytes(12))]),1)
  self.assertFalse((self.root/'data/chaos/plugins/01').exists())
 def test_vm_plugin_missing_cxb_is_rejected(self):
  # 反向: 清单说 vm 却只投了 .ko。
  cfg=b'id=x\nname=x\nkind=vm\nentry=main.cxb\ngranted=0\nevents=0\n'
  self.assertEqual(self._plugin('x',3,[('plugin.cfg',cfg),('plugin.ko',b'\x7fELF\x01'+bytes(32))]),1)
  self.assertFalse((self.root/'data/chaos/plugins/01').exists())
 def test_plugin_without_manifest_is_rejected(self):
  self.assertEqual(self._plugin('nomf',3,[('main.cxb',b'CXB1'+bytes(12))]),1)
  self.assertFalse((self.root/'data/chaos/plugins/01').exists())
 def test_plugin_without_kind_line_defaults_to_vm(self):
  # 没有 kind= 行按 vm 处理(与 plugin_loader 的缺省一致): .cxb 可装, .ko 不行。
  cfg=b'id=legacy\nname=legacy\nentry=main.cxb\ngranted=0\nevents=0\n'
  self.assertEqual(self._plugin('legacy',3,[('plugin.cfg',cfg),('main.cxb',b'CXB1'+bytes(12))]),0)
 def test_native_plugin_assets_are_allowed(self):
  # 原生插件也可以带 png/json 素材, 入口仍必须是 .ko。
  cfg=b'id=withasset\nname=w\nkind=native\nentry=plugin.ko\ngranted=0\nevents=0\n'
  files=[('plugin.cfg',cfg),('plugin.ko',b'\x7fELF\x01'+bytes(32)),
         ('icon.png',b'\x89PNG'+bytes(20)),('meta.json',b'{"a":1}')]
  self.assertEqual(self._plugin('withasset',3,files),0)
  root=self.root/'data/chaos/plugins/01'
  self.assertEqual((root/'icon.png').read_bytes(),b'\x89PNG'+bytes(20))
 def test_native_inventory_permissions_and_delete_releases_slot(self):
  def files(name):
   cfg=f'id={name}\nname={name}\nkind=native\nentry=plugin.ko\n'.encode()
   return [('plugin.cfg',cfg),('plugin.ko',b'\x7fELF\x01'+bytes(48)),('asset.bin',b'asset')]
  self.assertTrue(self.request(1)[1][3]&0x40)
  self.assertEqual(self._plugin('first',3,files('first')),0)
  self.assertEqual(self._plugin('second',3,files('second')),0)
  root=self.root/'data/chaos/plugins'
  request=lambda slot,action,name:self.request(0x68,bytes((slot,action))+name.encode())[0]
  listing=lambda: self.request(0x67,b'\x01')
  self.assertEqual(listing(),(0,b'\x11\x01\x00\x05\x05firstfirst\x02\x00\x06\x06secondsecond'))
  self.assertEqual(request(1,2,'first'),3)
  self.c.cc_test_android(1,0,3)
  self.assertEqual(request(1,2,'first'),0)
  self.assertEqual(request(2,2,'second'),0)
  self.assertEqual((root/'01/disabled').read_bytes(),b'\x01')
  self.assertEqual(listing()[1][2],1)
  self.assertEqual(request(1,1,'first'),0)
  self.assertEqual((root/'01/disabled').read_bytes(),b'')
  self.assertEqual(request(1,3,'first'),3)
  self.c.cc_test_android(1,0,7)
  self.assertEqual(request(1,3,'stale-id'),11)
  self.c.cc_test_fault(0,17)
  self.assertEqual(request(1,3,'first'),4)
  self.c.cc_test_fault(0,0)
  self.assertTrue((root/'01/plugin.cfg').exists())
  self.assertEqual(request(1,3,'first'),0)
  self.assertFalse((root/'01').exists())
  self.assertFalse((root/'.deleted-01').exists())
  self.assertEqual((root/'index.txt').read_bytes()[:16],b' '*16)
  self.assertTrue((root/'02/plugin.ko').exists())
  self.assertEqual(self._plugin('first',3,files('first')),0)
  self.assertTrue((root/'01/plugin.ko').exists())
 def test_native_delete_can_resume_after_directory_rename(self):
  cfg=b'id=interrupted\nname=Interrupted\nkind=native\nentry=plugin.ko\n'
  module=b'\x7fELF\x01'+bytes(48)
  self.assertEqual(self._plugin('interrupted',3,[('plugin.cfg',cfg),('plugin.ko',module)]),0)
  root=self.root/'data/chaos/plugins'
  self.c.cc_test_android(1,0,7)
  (root/'01').rename(root/'.deleted-01')
  self.assertEqual(self.request(0x67,b'\x01')[1][1:3],b'\x01\x02')
  self.assertEqual(self.request(0x68,b'\x01\x03interrupted')[0],0)
  self.assertFalse((root/'.deleted-01').exists())
  self.assertEqual((root/'index.txt').read_bytes(),b' '*128)
 def test_invalid_font_or_per_file_crc_never_publish(self):
  self.begin('broken',files=[('font.ttf',b'not a real font')]);self.decide()
  nm,b=self.files[0];self.assertEqual(self.request(0x62,struct.pack('<I',self.token)+path(nm)+struct.pack('<II',len(b),zlib.crc32(b)))[0],0)
  self.assertEqual(self.request(0x63,struct.pack('<II',self.token,0)+b)[0],0)
  self.assertEqual(self.request(0x64,struct.pack('<I',self.token))[0],1)
  self.assertFalse((self.root/'data/chaos/font/index.txt').exists())
  self.begin('badcrc');self.decide();nm,b=self.files[0]
  self.assertEqual(self.request(0x62,struct.pack('<I',self.token)+path(nm)+struct.pack('<II',len(b),zlib.crc32(b)^1))[0],0)
  self.assertEqual(self.request(0x63,struct.pack('<II',self.token,0)+b)[0],0)
  self.assertEqual(self.request(0x64,struct.pack('<I',self.token))[0],10)
  self.assertFalse((self.root/'data/chaos/font/index.txt').exists())
 def test_native_live_queue_starts_after_commit_and_requires_permissions(self):
  self.c.cc_test_live_reset()
  self.assertTrue(self.request(1)[1][3]&0x80)
  cfg=b'id=s541launcher\nname=Super Launcher\nkind=native\nentry=plugin.ko\n'
  self.begin('s541launcher',3,[('plugin.cfg',cfg),('plugin.ko',b'\x7fELF\x01'+bytes(32))])
  self.decide();self.send_files()
  self.assertEqual(self.c.cc_test_live_queued(),0)
  status,ticket=self.request(0x65,struct.pack('<I',self.token))
  self.assertEqual((status,len(ticket)),(0,13))
  self.assertEqual(self.c.cc_test_live_queued(),1)
  self.assertEqual(self.request(0x69,b's541launcher'),(0,b'\x01'))
  self.assertEqual(self.request(0x69,b'demopage'),(0,b'\x00'))
  self.c.cc_test_live_reset()
  self.assertEqual(self.request(0x68,b'\x01\x04s541launcher')[0],3)
  self.assertEqual(self.c.cc_test_live_queued(),0)
  self.c.cc_test_android(1,0,3)
  self.assertEqual(self.request(0x68,b'\x01\x04s541launcher')[0],0)
  self.assertEqual(self.c.cc_test_live_queued(),1)
  self.c.cc_test_live_reset()
  self.assertEqual(self.request(0x68,b'\x01\x02s541launcher')[0],0)
  self.assertEqual(self.request(0x68,b'\x01\x04s541launcher')[0],8)
  self.assertEqual(self.c.cc_test_live_queued(),0)
  self.assertEqual(self.request(0x68,b'\x01\x01s541launcher')[0],0)
  self.assertEqual(self.c.cc_test_live_queued(),1)
  self.assertEqual(self.open_write('/data/.chaos-native-live.ko',5)[0],3)
if __name__=='__main__':
 suite=unittest.TestSuite(PackageTests(n)for n in PackageTests.__dict__ if n.startswith('test_'));result=unittest.TextTestRunner(verbosity=2).run(suite);raise SystemExit(not result.wasSuccessful())
