import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:flutter/material.dart';

/// Callback returning `null` when report succeeds or a localized error string when it fails.
typedef ReportAbuseSubmitCallback = Future<String?> Function(
  AbuseReasonCode reason,
  String details,
);

/// Callback returning `true` when blocking the reported user succeeds.
typedef BlockReportedUserCallback = Future<bool> Function();

/// Store Safety abuse reporting dialog with immediate "Block this user" suggestion (`US-006`).
class ReportAbuseDialog extends StatefulWidget {
  const ReportAbuseDialog({
    required this.onSubmitReport,
    this.targetDisplayName,
    this.onBlockUser,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final ReportAbuseSubmitCallback onSubmitReport;
  final String? targetDisplayName;
  final BlockReportedUserCallback? onBlockUser;
  final String locale;

  @override
  State<ReportAbuseDialog> createState() => _ReportAbuseDialogState();
}

class _ReportAbuseDialogState extends State<ReportAbuseDialog> {
  final _detailsController = TextEditingController();
  AbuseReasonCode _selectedReason = AbuseReasonCode.spam;
  bool _isSubmitting = false;
  bool _reportSubmitted = false;
  bool _userBlocked = false;
  String? _errorMessage;

  @override
  void dispose() {
    _detailsController.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    setState(() {
      _isSubmitting = true;
      _errorMessage = null;
    });
    final error = await widget.onSubmitReport(_selectedReason, _detailsController.text);
    if (!mounted) return;
    setState(() {
      _isSubmitting = false;
      if (error == null) {
        _reportSubmitted = true;
      } else {
        _errorMessage = error;
      }
    });
  }

  Future<void> _blockUser() async {
    final blockCb = widget.onBlockUser;
    if (blockCb == null) return;
    setState(() {
      _isSubmitting = true;
      _errorMessage = null;
    });
    final blocked = await blockCb();
    if (!mounted) return;
    setState(() {
      _isSubmitting = false;
      _userBlocked = blocked;
    });
  }

  @override
  Widget build(BuildContext context) {
    final locale = widget.locale;
    return AlertDialog(
      title: Text(L10nKeys.resolve(L10nKeys.safetyReportTitle, locale: locale)),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            if (widget.targetDisplayName != null) ...<Widget>[
              Text(
                widget.targetDisplayName!,
                style: Theme.of(context).textTheme.titleSmall,
              ),
              const SizedBox(height: 8),
            ],
            if (!_reportSubmitted) ...<Widget>[
              DropdownButtonFormField<AbuseReasonCode>(
                initialValue: _selectedReason,
                decoration: InputDecoration(
                  labelText: L10nKeys.resolve(L10nKeys.safetyReportReasonLabel, locale: locale),
                  border: const OutlineInputBorder(),
                ),
                items: <DropdownMenuItem<AbuseReasonCode>>[
                  for (final reason in AbuseReasonCode.values)
                    DropdownMenuItem<AbuseReasonCode>(
                      value: reason,
                      child: Text(L10nKeys.resolve(reason.l10nKey, locale: locale)),
                    ),
                ],
                onChanged: _isSubmitting
                    ? null
                    : (value) {
                        if (value != null) {
                          setState(() => _selectedReason = value);
                        }
                      },
              ),
              const SizedBox(height: 12),
              TextField(
                controller: _detailsController,
                enabled: !_isSubmitting,
                maxLines: 3,
                maxLength: 500,
                decoration: InputDecoration(
                  labelText: L10nKeys.resolve(L10nKeys.safetyReportDetailsLabel, locale: locale),
                  border: const OutlineInputBorder(),
                ),
              ),
            ] else ...<Widget>[
              Text(L10nKeys.resolve(L10nKeys.safetyReportSubmitted, locale: locale)),
              const SizedBox(height: 12),
              if (widget.onBlockUser != null)
                _userBlocked
                    ? Text(
                        L10nKeys.resolve(L10nKeys.safetyReportBlockedDone, locale: locale),
                        style: TextStyle(color: Theme.of(context).colorScheme.primary),
                      )
                    : OutlinedButton.icon(
                        onPressed: _isSubmitting ? null : _blockUser,
                        icon: const Icon(Icons.block),
                        label: Text(
                          L10nKeys.resolve(L10nKeys.safetyReportBlockUser, locale: locale),
                        ),
                      ),
            ],
            if (_errorMessage != null) ...<Widget>[
              const SizedBox(height: 8),
              Text(
                _errorMessage!,
                style: TextStyle(color: Theme.of(context).colorScheme.error),
              ),
            ],
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(
          onPressed: _isSubmitting ? null : () => Navigator.of(context).pop(),
          child: Text(
            _reportSubmitted
                ? L10nKeys.resolve(L10nKeys.callActionClose, locale: locale)
                : 'Hủy',
          ),
        ),
        if (!_reportSubmitted)
          FilledButton(
            onPressed: _isSubmitting ? null : _submit,
            child: _isSubmitting
                ? const SizedBox(
                    width: 16,
                    height: 16,
                    child: CircularProgressIndicator(strokeWidth: 2),
                  )
                : Text(L10nKeys.resolve(L10nKeys.safetyReportSubmit, locale: locale)),
          ),
      ],
    );
  }
}
