# Draft of what the app would send a Windows server. In front come: $id $key $files (name,bytes,sha256;…). The files follow on stdin.
$ErrorActionPreference='Stop'
$out=[Console]::OpenStandardOutput();$in=[Console]::OpenStandardInput()
function Say($t){$b=[Text.Encoding]::ASCII.GetBytes("`n$id $t`n");$out.Write($b,0,$b.Length);$out.Flush()}
$core="$env:LOCALAPPDATA\zookeepr\core";$dir="$core\$key"
if(-not(Test-Path "$dir\zookeepr.exe")){
 $new="$core\.tmp-$id";[void](New-Item -ItemType Directory -Force "$new\conpty\x64");Say 'missing'
 $buf=New-Object byte[] 65536
 foreach($f in $files){$n=[long]$f[1];$h=[Security.Cryptography.SHA256]::Create();$s=[IO.File]::Create("$new\$($f[0])")
  while($n -gt 0){$r=$in.Read($buf,0,[Math]::Min($buf.Length,$n));if($r -le 0){Say 'damaged';exit 1};$s.Write($buf,0,$r);[void]$h.TransformBlock($buf,0,$r,$null,0);$n-=$r}
  $s.Close();[void]$h.TransformFinalBlock($buf,0,0);if((-join($h.Hash|%{$_.ToString('x2')})) -ne $f[2]){Say 'damaged';exit 1}}
 try{$v=& "$new\zookeepr.exe" --version}catch{Say "cannot-run $_";exit 1}
 Move-Item $new $dir;Say "installed $v"
}else{Say 'ready'}
$p=New-Object Diagnostics.ProcessStartInfo "$dir\zookeepr.exe",'core connect';$p.UseShellExecute=$false
$c=[Diagnostics.Process]::Start($p);$c.WaitForExit();exit $c.ExitCode
