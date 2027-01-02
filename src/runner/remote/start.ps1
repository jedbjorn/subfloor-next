$m='MARKER';$q=$input
[Console]::WriteLine("$m start");[Console]::Out.Flush()
$s=''
while($q.MoveNext()){
    if($q.Current -ceq "$m run end"){
        . ([scriptblock]::Create([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($s))))
        return
    }
    $s+=$q.Current
}
exit 1
