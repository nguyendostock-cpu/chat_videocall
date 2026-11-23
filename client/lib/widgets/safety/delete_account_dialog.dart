import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:flutter/material.dart';

/// Callback returning `null` on server confirmation or an error message if deletion failed.
typedef DeleteAccountConfirmCallback = Future<String?> Function(String currentPassword);

/// Store Safety in-app account deletion dialog requiring password re-entry (`US-006`).
///
/// Never clears local session unless [onConfirmDelete] returns `null` (server confirmed `204`).
class DeleteAccountDialog extends StatefulWidget {
  const DeleteAccountDialog({
    required this.onConfirmDelete,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final DeleteAccountConfirmCallback onConfirmDelete;
  final String locale;

  @override
  State<DeleteAccountDialog> createState() => _DeleteAccountDialogState();
}

class _DeleteAccountDialogState extends State<DeleteAccountDialog> {
  final _passwordController = TextEditingController();
  bool _isDeleting = false;
  String? _errorMessage;

  @override
  void dispose() {
    _passwordController.dispose();
    super.dispose();
  }

  Future<void> _confirm() async {
    final password = _passwordController.text;
    if (password.trim().isEmpty) {
      setState(() {
        _errorMessage = L10nKeys.resolve(
          L10nKeys.safetyDeletePasswordRequired,
          locale: widget.locale,
        );
      });
      return;
    }

    setState(() {
      _isDeleting = true;
      _errorMessage = null;
    });
    final error = await widget.onConfirmDelete(password);
    if (!mounted) return;
    if (error == null) {
      Navigator.of(context).pop(true);
      return;
    }
    setState(() {
      _isDeleting = false;
      _errorMessage = error;
    });
  }

  @override
  Widget build(BuildContext context) {
    final locale = widget.locale;
    final colors = Theme.of(context).colorScheme;

    return AlertDialog(
      title: Text(L10nKeys.resolve(L10nKeys.safetyDeleteTitle, locale: locale)),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Card(
              color: colors.errorContainer,
              child: Padding(
                padding: const EdgeInsets.all(12),
                child: Text(
                  L10nKeys.resolve(L10nKeys.safetyDeleteWarning, locale: locale),
                  style: TextStyle(color: colors.onErrorContainer),
                ),
              ),
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _passwordController,
              enabled: !_isDeleting,
              obscureText: true,
              decoration: InputDecoration(
                labelText: L10nKeys.resolve(L10nKeys.safetyDeletePasswordLabel, locale: locale),
                border: const OutlineInputBorder(),
              ),
            ),
            if (_errorMessage != null) ...<Widget>[
              const SizedBox(height: 8),
              Text(
                _errorMessage!,
                style: TextStyle(color: colors.error),
              ),
            ],
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(
          onPressed: _isDeleting ? null : () => Navigator.of(context).pop(false),
          child: const Text('Hủy'),
        ),
        FilledButton(
          style: FilledButton.styleFrom(backgroundColor: colors.error),
          onPressed: _isDeleting ? null : _confirm,
          child: _isDeleting
              ? const SizedBox(
                  width: 16,
                  height: 16,
                  child: CircularProgressIndicator(strokeWidth: 2),
                )
              : Text(L10nKeys.resolve(L10nKeys.safetyDeleteConfirm, locale: locale)),
        ),
      ],
    );
  }
}
