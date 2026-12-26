$s = Get-Content C:\OEM\secret.txt
& C:\OEM\setup.ps1 -Pub $s[0] -Password $s[1] -Vm
Copy-Item C:\zk\setup.log \\host.lan\Data\setup.log
Restart-Computer -Force
