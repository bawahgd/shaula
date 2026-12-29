# Runs a program and asks Windows not to go to sleep by itself until it ends. The
# screen may still turn off. Closing the lid or shutting down still stops it.
$program, $rest = $args
$power = Add-Type -PassThru -Namespace Training -Name Power -MemberDefinition @'
[DllImport("kernel32.dll")]
public static extern uint SetThreadExecutionState(uint flags);
'@
# ES_CONTINUOUS and ES_SYSTEM_REQUIRED
if ($power::SetThreadExecutionState([uint32]2147483649) -eq 0) {
    Write-Host "Could not ask Windows to stay awake. The games run anyway."
}
& $program @rest
exit $LASTEXITCODE
